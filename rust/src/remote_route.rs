//! Routing eligible heavy work to remote Linux workers (P3-1, #106).
//!
//! The pure policy behind the offline model in `experiments/host-106/`: explicit data
//! boundaries, platform compatibility, trusted input transfer (a manifest verified on both
//! sides), cost limits with local fallback, and result provenance. Nothing here runs a
//! process, opens a socket or touches the network: the caller supplies the inputs, the
//! remote workers' capabilities and the limits, and gets a decision it can record.
//!
//! Routing is off until a proof passes ([`Proven`]); with no proof the answer is always
//! [`Route::local`]. The model is deliberately mirrored by `experiments/host-106/router.py`;
//! `rust/tests/host_106.rs` holds the two to the same refusal codes.

use sha2::{Digest, Sha256};

/// Named refusal reasons, in the order checks run. The strings match the Python model.
pub const SECRET_LOCAL: &str = "secret-local";
pub const DATA_BOUNDARY: &str = "data-boundary";
pub const PLATFORM_INCOMPATIBLE: &str = "platform-incompatible";
pub const DIGEST_MISMATCH_INPUT: &str = "digest-mismatch-input";
pub const DIGEST_MISMATCH_OUTPUT: &str = "digest-mismatch-output";
pub const COST_LIMIT_BYTES: &str = "cost-limit-bytes";
pub const COST_LIMIT_TIME: &str = "cost-limit-time";
pub const COST_LIMIT_REQUESTS: &str = "cost-limit-requests";
pub const RUNTIME_TIME_LIMIT: &str = "runtime-time-limit";
pub const REMOTE_FAILURE: &str = "remote-failure";
pub const NO_REMOTE_WORKER: &str = "no-remote-worker";
pub const LOCAL_ONLY: &str = "local-only";
pub const BENEFIT_BELOW_LOCAL: &str = "benefit-below-local";
pub const NON_EQUIVALENT_OUTPUT: &str = "non-equivalent-output";
pub const ROUTING_NOT_PROVEN: &str = "routing-not-proven";

/// Every named refusal code, in a stable order. `experiments/host-106/router.py` has the
/// same list; `rust/tests/host_106.rs` holds the two equal.
pub const REFUSALS: [&str; 15] = [
    SECRET_LOCAL,
    DATA_BOUNDARY,
    PLATFORM_INCOMPATIBLE,
    DIGEST_MISMATCH_INPUT,
    DIGEST_MISMATCH_OUTPUT,
    COST_LIMIT_BYTES,
    COST_LIMIT_TIME,
    COST_LIMIT_REQUESTS,
    RUNTIME_TIME_LIMIT,
    REMOTE_FAILURE,
    NO_REMOTE_WORKER,
    LOCAL_ONLY,
    BENEFIT_BELOW_LOCAL,
    NON_EQUIVALENT_OUTPUT,
    ROUTING_NOT_PROVEN,
];

/// The manifest header added to every transfer, in bytes.
pub const MANIFEST_OVERHEAD_BYTES: u64 = 256;
/// Local pre-flight cost in milliseconds (hash inputs, build the manifest).
pub const PREFLIGHT_MS: u64 = 15;
/// Local verify cost in milliseconds (receive and hash the returned output).
pub const VERIFY_MS: u64 = 3;

/// The data boundary: what may leave the local machine.
///
/// `allowed_paths` is an explicit allow-list of globs for `public` inputs; nothing is
/// allowed by default. `secret_authorizations` maps a secret path to the SHA-256 of the
/// exact content a human authorized for remote transfer; a changed secret is refused
/// again. `private` paths never leave, authorized or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Boundary {
    pub allowed_paths: Vec<String>,
    pub secret_authorizations: Vec<(String, String)>,
}

impl Boundary {
    pub fn allow(&mut self, pattern: &str) {
        self.allowed_paths.push(pattern.to_string());
    }

    /// Separate, explicit authorization for one secret path and its exact content.
    /// Returns false (and changes nothing) when the path is not classified secret.
    pub fn authorize_secret(&mut self, path: &str, content: &[u8]) -> bool {
        if classify_path(path) != Classification::Secret {
            return false;
        }
        let digest = sha256_hex(content);
        self.secret_authorizations.push((path.to_string(), digest));
        true
    }

    pub fn allows_public(&self, path: &str) -> bool {
        let clean = clean_path(path);
        self.allowed_paths
            .iter()
            .any(|pattern| glob(pattern, &clean))
    }

    pub fn secret_authorized(&self, path: &str, content: &[u8]) -> bool {
        let digest = sha256_hex(content);
        self.secret_authorizations
            .iter()
            .any(|(authorized, allowed)| authorized == path && allowed == &digest)
    }

    /// The first named refusal among the inputs, in input order.
    pub fn first_violation(&self, inputs: &[InputFile]) -> Option<(&'static str, String)> {
        for item in inputs {
            match classify_path(&item.path) {
                Classification::Secret => {
                    if !self.secret_authorized(&item.path, &item.data) {
                        return Some((
                            SECRET_LOCAL,
                            format!(
                                "{} is secret and not separately authorized for remote transfer",
                                item.path
                            ),
                        ));
                    }
                }
                Classification::Private => {
                    return Some((
                        DATA_BOUNDARY,
                        format!(
                            "{} is private data and never leaves this machine",
                            item.path
                        ),
                    ));
                }
                Classification::Public => {
                    if !self.allows_public(&item.path) {
                        return Some((
                            DATA_BOUNDARY,
                            format!("{} is not on the remote allow-list", item.path),
                        ));
                    }
                }
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Classification {
    Public,
    Private,
    Secret,
}

const SECRET_PATTERNS: [&str; 12] = [
    ".env",
    ".env.*",
    "*.pem",
    "*.key",
    "*.p12",
    "id_rsa",
    "id_rsa.*",
    "id_ed25519",
    "credentials*",
    "secrets/**",
    "**/secrets/**",
    "*secret*",
];
const PRIVATE_PATTERNS: [&str; 7] = [
    "private/**",
    "**/private/**",
    "pii/**",
    "**/pii/**",
    "local-only/**",
    "*.private",
    "*.internal",
];

/// Normalize a relative path: forward slashes, no leading `./` (never strip a dotfile).
fn clean_path(path: &str) -> String {
    let mut clean = path.replace('\\', "/");
    while let Some(rest) = clean.strip_prefix("./") {
        clean = rest.to_string();
    }
    clean.trim_start_matches('/').to_string()
}

/// Classify an input path: `secret`, `private` or `public`. Secret wins over private.
pub fn classify_path(path: &str) -> Classification {
    let clean = clean_path(path);
    let base = clean.rsplit('/').next().unwrap_or(&clean);
    if SECRET_PATTERNS
        .iter()
        .any(|pattern| glob(pattern, &clean) || glob(pattern, base))
    {
        return Classification::Secret;
    }
    if PRIVATE_PATTERNS.iter().any(|pattern| glob(pattern, &clean)) {
        return Classification::Private;
    }
    Classification::Public
}

/// A small glob: `*` and `**` match any run of characters (including `/`), `?` one.
fn glob(pattern: &str, text: &str) -> bool {
    fn matches(p: &[u8], t: &[u8]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some(b'*') => {
                let rest = if p.get(1) == Some(&b'*') {
                    &p[2..]
                } else {
                    &p[1..]
                };
                matches(rest, t) || (!t.is_empty() && matches(p, &t[1..]))
            }
            Some(b'?') => !t.is_empty() && matches(&p[1..], &t[1..]),
            Some(ch) => t.first() == Some(ch) && matches(&p[1..], &t[1..]),
        }
    }
    matches(pattern.as_bytes(), text.as_bytes())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputFile {
    pub path: String,
    pub data: Vec<u8>,
}

impl InputFile {
    pub fn new(path: &str, data: &[u8]) -> InputFile {
        InputFile {
            path: path.to_string(),
            data: data.to_vec(),
        }
    }
    pub fn size(&self) -> u64 {
        self.data.len() as u64
    }
    pub fn digest(&self) -> String {
        sha256_hex(&self.data)
    }
    pub fn classification(&self) -> Classification {
        classify_path(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub files: Vec<ManifestEntry>,
    pub digest: String,
}

/// The transfer manifest: path, size and SHA-256 only, never bytes or values.
/// Sorted by path, so the digest does not depend on enumeration order.
pub fn build_manifest(inputs: &[InputFile]) -> Manifest {
    let mut ordered: Vec<&InputFile> = inputs.iter().collect();
    ordered.sort_by(|a, b| a.path.cmp(&b.path));
    let files: Vec<ManifestEntry> = ordered
        .iter()
        .map(|item| ManifestEntry {
            path: item.path.clone(),
            size: item.size(),
            sha256: item.digest(),
        })
        .collect();
    let canonical: Vec<String> = files
        .iter()
        .map(|entry| {
            format!(
                r#"{{"path":"{}","sha256":"{}","size":{}}}"#,
                entry.path, entry.sha256, entry.size
            )
        })
        .collect();
    let canonical = format!("[{}]", canonical.join(","));
    Manifest {
        files,
        digest: sha256_hex(canonical.as_bytes()),
    }
}

/// The manifest digest the receiver computes from the bytes it actually got.
pub fn received_manifest_digest(files: &[(String, Vec<u8>)]) -> String {
    let inputs: Vec<InputFile> = files
        .iter()
        .map(|(path, data)| InputFile::new(path, data))
        .collect();
    build_manifest(&inputs).digest
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
    pub os: String,
    pub arch: String,
    pub toolchain: String,
}

impl Platform {
    pub fn new(os: &str, arch: &str, toolchain: &str) -> Platform {
        Platform {
            os: os.to_string(),
            arch: arch.to_string(),
            toolchain: toolchain.to_string(),
        }
    }
    pub fn label(&self) -> String {
        format!("{}/{}/{}", self.os, self.arch, self.toolchain)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub name: String,
    pub local_ms: u64,
    pub remote_ms: u64,
    pub requires_os: Vec<String>,
    pub requires_arch: Option<Vec<String>>,
    pub requires_toolchain: Option<Vec<String>>,
    pub platform_sensitive: bool,
    pub local_only: bool,
    pub output_bytes: u64,
}

impl Job {
    /// A portable job that requires Linux and a given toolchain.
    pub fn new(name: &str, local_ms: u64, remote_ms: u64, toolchain: &str) -> Job {
        Job {
            name: name.to_string(),
            local_ms,
            remote_ms,
            requires_os: vec!["linux".to_string()],
            requires_arch: None,
            requires_toolchain: Some(vec![toolchain.to_string()]),
            platform_sensitive: false,
            local_only: false,
            output_bytes: 4_096,
        }
    }

    /// Why this worker cannot run the job, or `None` when compatible.
    pub fn platform_problem(&self, worker: &Platform, local: &Platform) -> Option<String> {
        if !self.requires_os.iter().any(|os| os == &worker.os) {
            return Some(format!(
                "needs OS {} but worker is {}",
                self.requires_os.join("|"),
                worker.os
            ));
        }
        if let Some(archs) = &self.requires_arch {
            if !archs.iter().any(|arch| arch == &worker.arch) {
                return Some(format!(
                    "needs arch {} but worker is {}",
                    archs.join("|"),
                    worker.arch
                ));
            }
        }
        if let Some(toolchains) = &self.requires_toolchain {
            if !toolchains
                .iter()
                .any(|toolchain| toolchain == &worker.toolchain)
            {
                return Some(format!(
                    "needs toolchain {} but worker has {}",
                    toolchains.join("|"),
                    worker.toolchain
                ));
            }
        }
        if self.platform_sensitive && worker != local {
            return Some(format!(
                "platform-sensitive output needs {}, not {}",
                local.label(),
                worker.label()
            ));
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    pub name: String,
    pub platform: Platform,
    pub remote: bool,
    pub speed_percent: u64,
    pub queue_ms: u64,
    pub rtt_ms: u64,
    pub bytes_per_ms: u64,
    pub available: bool,
}

impl Worker {
    pub fn remote(name: &str, platform: Platform) -> Worker {
        Worker {
            name: name.to_string(),
            platform,
            remote: true,
            speed_percent: 100,
            queue_ms: 0,
            rtt_ms: 25,
            bytes_per_ms: 20_000,
            available: true,
        }
    }
    pub fn transfer_out_ms(&self, bytes: u64) -> u64 {
        self.rtt_ms + bytes.div_ceil(self.bytes_per_ms.max(1))
    }
    pub fn transfer_back_ms(&self, bytes: u64) -> u64 {
        self.rtt_ms + bytes.div_ceil(self.bytes_per_ms.max(1))
    }
    pub fn compute_ms(&self, job: &Job) -> u64 {
        (job.remote_ms * self.speed_percent).div_ceil(100)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Maximum transfer bytes in and out per session; `None` means no limit.
    pub max_bytes: Option<u64>,
    /// Maximum seconds of remote time per session; `None` means no limit.
    pub max_seconds: Option<u64>,
    /// Maximum remote requests per session; `None` means no limit.
    pub max_requests: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Budget {
    pub requests_used: u64,
    pub bytes_sent: u64,
    pub remote_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// Eligible: send to the named remote worker (its index in the worker list).
    Remote(usize),
    /// Stay or fall back to the local worker, with the named reason.
    Local(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub route: Route,
    pub detail: String,
    pub estimated_ms: u64,
}

impl Decision {
    fn local(refusal: &'static str, detail: impl Into<String>, local_ms: u64) -> Decision {
        Decision {
            route: Route::Local(refusal),
            detail: detail.into(),
            estimated_ms: local_ms,
        }
    }
    pub fn refusal(&self) -> Option<&'static str> {
        match self.route {
            Route::Local(code) => Some(code),
            Route::Remote(_) => None,
        }
    }
}

/// Whether routing is allowed: only after fallback, provenance and equivalence were proven.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proven(pub bool);

pub fn preflight_bytes(inputs: &[InputFile], job: &Job) -> (u64, u64) {
    let payload: u64 = inputs.iter().map(InputFile::size).sum();
    (payload + MANIFEST_OVERHEAD_BYTES, job.output_bytes)
}

pub fn estimate_ms(worker: &Worker, job: &Job, inputs: &[InputFile]) -> u64 {
    let (bytes_out, bytes_back) = preflight_bytes(inputs, job);
    PREFLIGHT_MS
        + worker.transfer_out_ms(bytes_out)
        + worker.queue_ms
        + worker.compute_ms(job)
        + worker.transfer_back_ms(bytes_back)
        + VERIFY_MS
}

/// Eligibility and routing decision for one job. Checks run in this order; the first
/// refusal names the reason: local-only, not proven, data boundary, platform, cost limits
/// (requests, bytes, estimated time), then benefit against the local run.
pub fn decide(
    job: &Job,
    inputs: &[InputFile],
    boundary: &Boundary,
    local: &Platform,
    workers: &[Worker],
    limits: Limits,
    budget: &Budget,
    proven: Proven,
) -> Decision {
    if job.local_only {
        return Decision::local(LOCAL_ONLY, "job is marked local-only", job.local_ms);
    }
    if !proven.0 {
        return Decision::local(
            ROUTING_NOT_PROVEN,
            "routing is disabled until the proof passes",
            job.local_ms,
        );
    }
    if let Some((code, detail)) = boundary.first_violation(inputs) {
        return Decision::local(code, detail, job.local_ms);
    }
    let remotes: Vec<(usize, &Worker)> = workers
        .iter()
        .enumerate()
        .filter(|(_, worker)| worker.remote && worker.available)
        .collect();
    if remotes.is_empty() {
        return Decision::local(NO_REMOTE_WORKER, "no available remote worker", job.local_ms);
    }
    let mut compatible: Vec<(u64, usize, &Worker)> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for (index, worker) in &remotes {
        match job.platform_problem(&worker.platform, local) {
            None => compatible.push((estimate_ms(worker, job, inputs), *index, worker)),
            Some(problem) => problems.push(format!("{}: {}", worker.name, problem)),
        }
    }
    if compatible.is_empty() {
        return Decision::local(PLATFORM_INCOMPATIBLE, problems.join("; "), job.local_ms);
    }
    compatible.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.name.cmp(&b.2.name)));
    let (estimate, index, _chosen) = compatible[0];
    let (bytes_out, bytes_back) = preflight_bytes(inputs, job);
    if let Some(max_requests) = limits.max_requests {
        if budget.requests_used + 1 > max_requests {
            return Decision::local(
                COST_LIMIT_REQUESTS,
                format!(
                    "request {} exceeds limit {}",
                    budget.requests_used + 1,
                    max_requests
                ),
                job.local_ms,
            );
        }
    }
    if let Some(max_bytes) = limits.max_bytes {
        let total = bytes_out.saturating_add(bytes_back);
        if budget.bytes_sent.saturating_add(total) > max_bytes {
            return Decision::local(
                COST_LIMIT_BYTES,
                format!("{total} bytes in+out exceeds limit of {max_bytes} bytes"),
                job.local_ms,
            );
        }
    }
    if let Some(max_seconds) = limits.max_seconds {
        if budget.remote_ms.saturating_add(estimate) > max_seconds * 1000 {
            return Decision::local(
                COST_LIMIT_TIME,
                format!(
                    "estimated {estimate} ms exceeds limit of {} ms",
                    max_seconds * 1000
                ),
                job.local_ms,
            );
        }
    }
    if estimate >= job.local_ms {
        return Decision::local(
            BENEFIT_BELOW_LOCAL,
            format!(
                "remote estimate {estimate} ms is not faster than local {} ms",
                job.local_ms
            ),
            job.local_ms,
        );
    }
    Decision {
        route: Route::Remote(index),
        detail: String::new(),
        estimated_ms: estimate,
    }
}

/// Result provenance: where a result came from and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub job: String,
    pub route: &'static str,
    pub worker: String,
    pub worker_platform: String,
    pub refusal: Option<&'static str>,
    pub refusal_detail: String,
    pub input_digest: String,
    pub output_digest: String,
    pub local_output_digest: String,
    pub bytes_out: u64,
    pub bytes_back: u64,
    pub preflight_ms: u64,
    pub transfer_out_ms: u64,
    pub queue_ms: u64,
    pub remote_compute_ms: u64,
    pub local_compute_ms: u64,
    pub transfer_back_ms: u64,
    pub verify_ms: u64,
    pub total_ms: u64,
}

impl Provenance {
    pub fn equivalent(&self) -> bool {
        self.output_digest == self.local_output_digest
    }
}

/// The digest a local run produces: the equivalence reference for every job.
pub fn local_result_digest(job: &Job, inputs: &[InputFile], platform: &Platform) -> String {
    let manifest = build_manifest(inputs);
    sha256_hex(&output_bytes_for(job, &manifest.digest, platform))
}

/// Deterministic synthetic output bytes for a job. A portable job's bytes are the same on
/// every platform; a platform-sensitive job folds the executing platform in, so running it
/// elsewhere gives a different digest.
pub fn output_bytes_for(job: &Job, input_digest: &str, platform: &Platform) -> Vec<u8> {
    let mut material = format!("host106-output/v1\n{}\n{}\n", job.name, input_digest);
    if job.platform_sensitive {
        material.push_str(&platform.label());
        material.push('\n');
    }
    let seed = sha256_raw(material.as_bytes());
    let mut chunk = Vec::with_capacity(32 * 32);
    for index in 0..32u8 {
        let mut block = [0u8; 33];
        block[..32].copy_from_slice(&seed);
        block[32] = index;
        chunk.extend_from_slice(&sha256_raw(&block));
    }
    let size = job.output_bytes as usize;
    let repeats = size / chunk.len() + 1;
    let mut out = Vec::with_capacity(chunk.len() * repeats);
    for _ in 0..repeats {
        out.extend_from_slice(&chunk);
    }
    out.truncate(size);
    out
}

/// A receiver's verdict after one transfer: the digest it computed from the bytes it got
/// and, on a match, the bytes to return. Never executes on a mismatch.
pub fn verify_input_transfer(sender_digest: &str, files: &[(String, Vec<u8>)]) -> bool {
    received_manifest_digest(files) == sender_digest
}

/// The local check of returned output bytes: the received digest must equal the digest the
/// worker reported, and (for equivalence) the digest a local run would have produced.
pub fn verify_output(reported: &str, bytes: &[u8], local_digest: &str) -> Result<(), &'static str> {
    let received = sha256_hex(bytes);
    if received != reported {
        return Err(DIGEST_MISMATCH_OUTPUT);
    }
    if received != local_digest {
        return Err(NON_EQUIVALENT_OUTPUT);
    }
    Ok(())
}

/// A completed local run's provenance (the fallback baseline).
pub fn local_provenance(
    job: &Job,
    inputs: &[InputFile],
    platform: &Platform,
    route: &'static str,
    refusal: Option<&'static str>,
    refusal_detail: &str,
) -> Provenance {
    let manifest = build_manifest(inputs);
    let digest = local_result_digest(job, inputs, platform);
    Provenance {
        job: job.name.clone(),
        route,
        worker: "local".to_string(),
        worker_platform: platform.label(),
        refusal,
        refusal_detail: refusal_detail.to_string(),
        input_digest: manifest.digest,
        output_digest: digest.clone(),
        local_output_digest: digest,
        bytes_out: 0,
        bytes_back: 0,
        preflight_ms: 0,
        transfer_out_ms: 0,
        queue_ms: 0,
        remote_compute_ms: 0,
        local_compute_ms: job.local_ms,
        transfer_back_ms: 0,
        verify_ms: 0,
        total_ms: job.local_ms,
    }
}

/// Charge one remote attempt against the session budget: one request, the bytes sent, and
/// the actual remote milliseconds once known. Called only when a remote attempt is made.
pub fn charge_attempt(budget: &mut Budget, bytes_out: u64, actual_ms: u64) {
    budget.requests_used += 1;
    budget.bytes_sent = budget.bytes_sent.saturating_add(bytes_out);
    budget.remote_ms = budget.remote_ms.saturating_add(actual_ms);
}

/// The measured phases of one remote attempt, supplied by the caller that moved the bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub bytes_out: u64,
    pub bytes_back: u64,
    pub transfer_out_ms: u64,
    pub queue_ms: u64,
    pub remote_compute_ms: u64,
    pub transfer_back_ms: u64,
    pub verify_ms: u64,
    /// What the worker said the output digest was, and the bytes it returned.
    pub reported_output_digest: String,
    pub output_bytes: Vec<u8>,
    /// Digest the receiver computed from the input bytes it got, when it could report one.
    pub received_input_digest: Option<String>,
    /// A worker-side failure message; `Some` means nothing ran.
    pub failure: Option<String>,
}

impl Attempt {
    pub fn total_ms(&self) -> u64 {
        PREFLIGHT_MS
            + self.transfer_out_ms
            + self.queue_ms
            + self.remote_compute_ms
            + self.transfer_back_ms
            + self.verify_ms
    }
}

/// Verify one remote attempt and record its provenance. Every failure ends on the local
/// worker: the output digest is the local run's, the refusal names the reason, and the
/// wasted remote phases stay visible in the provenance and total time.
pub fn settle_attempt(
    job: &Job,
    inputs: &[InputFile],
    local: &Platform,
    worker: &Worker,
    limits: Limits,
    budget: &Budget,
    attempt: &Attempt,
) -> Provenance {
    let manifest = build_manifest(inputs);
    let local_digest = local_result_digest(job, inputs, local);
    let actual_total = attempt.total_ms();

    let fallback = |code: &'static str, detail: String| Provenance {
        job: job.name.clone(),
        route: "local-fallback",
        worker: "local".to_string(),
        worker_platform: local.label(),
        refusal: Some(code),
        refusal_detail: detail,
        input_digest: manifest.digest.clone(),
        output_digest: local_digest.clone(),
        local_output_digest: local_digest.clone(),
        bytes_out: attempt.bytes_out,
        bytes_back: attempt.bytes_back,
        preflight_ms: PREFLIGHT_MS,
        transfer_out_ms: attempt.transfer_out_ms,
        queue_ms: attempt.queue_ms,
        remote_compute_ms: attempt.remote_compute_ms,
        local_compute_ms: job.local_ms,
        transfer_back_ms: attempt.transfer_back_ms,
        verify_ms: attempt.verify_ms,
        total_ms: actual_total.saturating_add(job.local_ms),
    };

    if let Some(failure) = &attempt.failure {
        if let Some(received) = &attempt.received_input_digest {
            if received != &manifest.digest {
                return fallback(
                    DIGEST_MISMATCH_INPUT,
                    format!(
                        "receiver manifest digest {received} differs from sender {}; refused before execution",
                        manifest.digest
                    ),
                );
            }
        }
        return fallback(REMOTE_FAILURE, failure.clone());
    }
    if let Err(code) = verify_output(
        &attempt.reported_output_digest,
        &attempt.output_bytes,
        &local_digest,
    ) {
        let detail = if code == DIGEST_MISMATCH_OUTPUT {
            format!(
                "received output digest {} differs from reported {}",
                sha256_hex(&attempt.output_bytes),
                attempt.reported_output_digest
            )
        } else {
            format!(
                "remote output {} is not the local output {}",
                sha256_hex(&attempt.output_bytes),
                local_digest
            )
        };
        return fallback(code, detail);
    }
    if let Some((code, detail)) = runtime_time_limit(limits, budget, actual_total) {
        return fallback(code, detail);
    }
    Provenance {
        job: job.name.clone(),
        route: "remote",
        worker: worker.name.clone(),
        worker_platform: worker.platform.label(),
        refusal: None,
        refusal_detail: String::new(),
        input_digest: manifest.digest,
        output_digest: sha256_hex(&attempt.output_bytes),
        local_output_digest: local_digest,
        bytes_out: attempt.bytes_out,
        bytes_back: attempt.bytes_back,
        preflight_ms: PREFLIGHT_MS,
        transfer_out_ms: attempt.transfer_out_ms,
        queue_ms: attempt.queue_ms,
        remote_compute_ms: attempt.remote_compute_ms,
        local_compute_ms: 0,
        transfer_back_ms: attempt.transfer_back_ms,
        verify_ms: attempt.verify_ms,
        total_ms: actual_total,
    }
}

/// Enforce a runtime cost after an actual attempt: the wall time the remote attempt really
/// took may exceed the pre-flight estimate. Returns the refusal when over the limit.
pub fn runtime_time_limit(
    limits: Limits,
    budget: &Budget,
    actual_total_ms: u64,
) -> Option<(&'static str, String)> {
    let max_seconds = limits.max_seconds?;
    let session = budget.remote_ms.saturating_add(actual_total_ms);
    (session > max_seconds * 1000).then(|| {
        (
            RUNTIME_TIME_LIMIT,
            format!(
                "actual {actual_total_ms} ms (session {session} ms) exceeds limit of {} ms",
                max_seconds * 1000
            ),
        )
    })
}

/// Hex SHA-256 of bytes, in lowercase.
pub fn sha256_hex(data: &[u8]) -> String {
    sha256_raw(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha256_raw(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> Platform {
        Platform::new("darwin", "arm64", "node-26")
    }
    fn linux_arm64() -> Platform {
        Platform::new("linux", "arm64", "node-22")
    }
    fn worker(name: &str, platform: Platform) -> Worker {
        let mut worker = Worker::remote(name, platform);
        worker.queue_ms = 60;
        worker
    }
    fn job() -> Job {
        Job::new("j", 10_000, 2_000, "node-22")
    }
    fn inputs() -> Vec<InputFile> {
        vec![InputFile::new("src/a.ts", &vec![b'x'; 4_000])]
    }
    fn boundary() -> Boundary {
        let mut boundary = Boundary::default();
        boundary.allow("src/**");
        boundary
    }

    #[test]
    fn paths_are_classified_secret_private_or_public() {
        assert_eq!(classify_path(".env"), Classification::Secret);
        assert_eq!(
            classify_path("config/.env.production"),
            Classification::Secret
        );
        assert_eq!(classify_path("keys/id_rsa"), Classification::Secret);
        assert_eq!(classify_path("certs/api.pem"), Classification::Secret);
        assert_eq!(classify_path("secrets/token.txt"), Classification::Secret);
        assert_eq!(
            classify_path("private/pii/customers.csv"),
            Classification::Private
        );
        assert_eq!(classify_path("pii/export.json"), Classification::Private);
        assert_eq!(classify_path("src/app.ts"), Classification::Public);
        assert_eq!(classify_path("./src/app.ts"), Classification::Public);
        assert_eq!(classify_path("docs/readme.md"), Classification::Public);
    }

    #[test]
    fn secret_in_inputs_is_refused_local_until_separately_authorized() {
        let boundary = boundary();
        let mut with_env = inputs();
        with_env.push(InputFile::new(".env", b"API_KEY=top-secret\n"));
        let decision = decide(
            &job(),
            &with_env,
            &boundary,
            &local(),
            &[worker("a", linux_arm64())],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(decision.refusal(), Some(SECRET_LOCAL));
        assert!(decision.detail.contains(".env"));

        let mut authorized = boundary;
        assert!(
            !authorized.authorize_secret("src/a.ts", b"x"),
            "a public path is not a secret"
        );
        assert!(authorized.authorize_secret(".env", b"API_KEY=top-secret\n"));
        let decision = decide(
            &job(),
            &with_env,
            &authorized,
            &local(),
            &[worker("a", linux_arm64())],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(decision.route, Route::Remote(0));

        let mut changed = with_env;
        changed[1] = InputFile::new(".env", b"API_KEY=changed\n");
        let decision = decide(
            &job(),
            &changed,
            &authorized,
            &local(),
            &[worker("a", linux_arm64())],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(decision.refusal(), Some(SECRET_LOCAL));
    }

    #[test]
    fn private_and_unlisted_inputs_never_leave() {
        let boundary = boundary();
        for path in ["private/customers.csv", "pii/rows.json", "other/notes.txt"] {
            let inputs = vec![InputFile::new(path, b"data")];
            let decision = decide(
                &job(),
                &inputs,
                &boundary,
                &local(),
                &[worker("a", linux_arm64())],
                Limits::default(),
                &Budget::default(),
                Proven(true),
            );
            assert_eq!(decision.refusal(), Some(DATA_BOUNDARY), "{path}");
        }
    }

    #[test]
    fn manifest_carries_no_values_and_is_order_independent() {
        let a = InputFile::new("src/a.ts", b"alpha");
        let b = InputFile::new("src/b.ts", b"beta");
        let manifest = build_manifest(&[a.clone(), b.clone()]);
        assert_eq!(
            manifest.digest,
            build_manifest(&[b.clone(), a.clone()]).digest
        );
        assert_ne!(
            manifest.digest,
            build_manifest(&[InputFile::new("src/a.ts", b"alphA"), b.clone()]).digest
        );
        assert_ne!(
            manifest.digest,
            build_manifest(&[a, InputFile::new("src/renamed.ts", b"beta")]).digest
        );
        let secret = build_manifest(&[InputFile::new(".env", b"API_KEY=super-secret\n")]);
        let json = format!("{:?}", secret.files);
        assert!(!json.contains("super-secret"));
        assert_eq!(secret.files[0].sha256.len(), 64);
    }

    #[test]
    fn platform_matrix_accepts_and_refuses() {
        let w = linux_arm64();
        let mut job = job();
        assert_eq!(job.platform_problem(&w, &local()), None);
        job.requires_os = vec!["windows".to_string()];
        assert!(job.platform_problem(&w, &local()).unwrap().contains("OS"));
        let mut job = Job::new("j", 10, 10, "node-22");
        job.requires_arch = Some(vec!["x86_64".to_string()]);
        assert!(job.platform_problem(&w, &local()).unwrap().contains("arch"));
        let job = Job::new("j", 10, 10, "node-26");
        assert!(job
            .platform_problem(&w, &local())
            .unwrap()
            .contains("toolchain"));
        let mut job = Job::new("j", 10, 10, "node-22");
        job.platform_sensitive = true;
        assert!(job
            .platform_problem(&w, &local())
            .unwrap()
            .contains("platform-sensitive"));
        let mut job = Job::new("j", 10, 10, "node-26");
        job.requires_os = vec!["darwin".to_string()];
        job.platform_sensitive = true;
        assert_eq!(job.platform_problem(&local(), &local()), None);
    }

    #[test]
    fn incompatible_platform_and_no_worker_fall_back_local() {
        let mut native = Job::new("native", 12_000, 3_000, "node-26");
        native.platform_sensitive = true;
        let decision = decide(
            &native,
            &inputs(),
            &boundary(),
            &local(),
            &[worker("a", linux_arm64())],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(decision.refusal(), Some(PLATFORM_INCOMPATIBLE));
        let mut down = worker("a", linux_arm64());
        down.available = false;
        let decision = decide(
            &job(),
            &inputs(),
            &boundary(),
            &local(),
            &[down],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(decision.refusal(), Some(NO_REMOTE_WORKER));
    }

    #[test]
    fn the_fastest_compatible_worker_is_chosen() {
        let mut slow = worker("slow", linux_arm64());
        slow.queue_ms = 500;
        let mut fast = worker("fast", linux_arm64());
        fast.queue_ms = 10;
        let decision = decide(
            &job(),
            &inputs(),
            &boundary(),
            &local(),
            &[slow, fast],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(decision.route, Route::Remote(1));
    }

    #[test]
    fn tampered_input_and_output_are_refused_and_fall_back() {
        let manifest = build_manifest(&inputs());
        assert!(verify_input_transfer(
            &manifest.digest,
            &[("src/a.ts".to_string(), vec![b'x'; 4_000])]
        ));
        assert!(!verify_input_transfer(
            &manifest.digest,
            &[("src/a.ts".to_string(), vec![b'y'; 4_000])]
        ));

        let target = job();
        let platform = linux_arm64();
        let output = output_bytes_for(&target, &manifest.digest, &platform);
        let local_digest = local_result_digest(&target, &inputs(), &local());
        assert_eq!(
            sha256_hex(&output),
            local_digest,
            "a portable job is equivalent across platforms"
        );
        assert_eq!(
            verify_output(&sha256_hex(&output), &output, &local_digest),
            Ok(())
        );
        let mut changed = output.clone();
        changed[0] ^= 1;
        assert_eq!(
            verify_output(&sha256_hex(&output), &changed, &local_digest),
            Err(DIGEST_MISMATCH_OUTPUT)
        );
        let mut drifted = output.clone();
        drifted.push(b'!');
        let reported = sha256_hex(&drifted);
        assert_eq!(
            verify_output(&reported, &drifted, &local_digest),
            Err(NON_EQUIVALENT_OUTPUT)
        );
        let mut native = target.clone();
        native.platform_sensitive = true;
        let native_local = local_result_digest(&native, &inputs(), &local());
        let native_remote = output_bytes_for(&native, &manifest.digest, &platform);
        assert_ne!(
            native_local,
            sha256_hex(&native_remote),
            "a platform-sensitive job differs elsewhere"
        );
    }

    #[test]
    fn limits_refuse_before_any_bytes_move_or_at_runtime() {
        let target = job();
        let inputs = inputs();
        let worker = worker("a", linux_arm64());
        let budget = Budget::default();
        let byte_limit = Limits {
            max_bytes: Some(100),
            ..Limits::default()
        };
        let d = decide(
            &target,
            &inputs,
            &boundary(),
            &local(),
            &[worker.clone()],
            byte_limit,
            &budget,
            Proven(true),
        );
        assert_eq!(d.refusal(), Some(COST_LIMIT_BYTES));
        let time_limit = Limits {
            max_seconds: Some(2),
            ..Limits::default()
        };
        let d = decide(
            &target,
            &inputs,
            &boundary(),
            &local(),
            &[worker.clone()],
            time_limit,
            &budget,
            Proven(true),
        );
        assert_eq!(d.refusal(), Some(COST_LIMIT_TIME));
        let request_limit = Limits {
            max_requests: Some(0),
            ..Limits::default()
        };
        let d = decide(
            &target,
            &inputs,
            &boundary(),
            &local(),
            &[worker.clone()],
            request_limit,
            &budget,
            Proven(true),
        );
        assert_eq!(d.refusal(), Some(COST_LIMIT_REQUESTS));

        let limits = Limits {
            max_seconds: Some(40),
            ..Limits::default()
        };
        let mut budget = Budget::default();
        budget.remote_ms = 30_000;
        assert_eq!(runtime_time_limit(limits, &budget, 5_000), None);
        let over = runtime_time_limit(limits, &budget, 15_000).expect("over the 40 s limit");
        assert_eq!(over.0, RUNTIME_TIME_LIMIT);
        assert_eq!(
            runtime_time_limit(Limits::default(), &Budget::default(), 10_000_000),
            None
        );
    }

    #[test]
    fn requests_are_shared_across_jobs_in_one_budget() {
        let limits = Limits {
            max_requests: Some(2),
            ..Limits::default()
        };
        let mut budget = Budget::default();
        let worker = worker("a", linux_arm64());
        let inputs = inputs();
        let job_long = Job {
            local_ms: 100_000,
            ..job()
        };
        for _ in 0..2 {
            let decision = decide(
                &job_long,
                &inputs,
                &boundary(),
                &local(),
                &[worker.clone()],
                limits,
                &budget,
                Proven(true),
            );
            assert_eq!(decision.route, Route::Remote(0));
            charge_attempt(
                &mut budget,
                preflight_bytes(&inputs, &job_long).0,
                decision.estimated_ms,
            );
        }
        let decision = decide(
            &job_long,
            &inputs,
            &boundary(),
            &local(),
            &[worker.clone()],
            limits,
            &budget,
            Proven(true),
        );
        assert_eq!(decision.refusal(), Some(COST_LIMIT_REQUESTS));
        assert_eq!(budget.requests_used, 2);
    }

    #[test]
    fn no_benefit_and_local_only_stay_local() {
        let mut busy = worker("a", linux_arm64());
        busy.queue_ms = 5_000;
        let mut tiny = job();
        tiny.local_ms = 1_000;
        tiny.remote_ms = 300;
        let d = decide(
            &tiny,
            &inputs(),
            &boundary(),
            &local(),
            &[busy],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(d.refusal(), Some(BENEFIT_BELOW_LOCAL));
        let mut local_only = job();
        local_only.local_only = true;
        let d = decide(
            &local_only,
            &inputs(),
            &boundary(),
            &local(),
            &[worker("a", linux_arm64())],
            Limits::default(),
            &Budget::default(),
            Proven(true),
        );
        assert_eq!(d.refusal(), Some(LOCAL_ONLY));
    }

    #[test]
    fn routing_is_off_until_the_proof_passes() {
        let d = decide(
            &job(),
            &inputs(),
            &boundary(),
            &local(),
            &[worker("a", linux_arm64())],
            Limits::default(),
            &Budget::default(),
            Proven(false),
        );
        assert_eq!(d.refusal(), Some(ROUTING_NOT_PROVEN));
        let provenance = local_provenance(
            &job(),
            &inputs(),
            &local(),
            "local",
            Some(ROUTING_NOT_PROVEN),
            "not proven",
        );
        assert_eq!(provenance.route, "local");
        assert_eq!(provenance.refusal, Some(ROUTING_NOT_PROVEN));
        assert_eq!(provenance.bytes_out, 0);
        assert!(provenance.equivalent());
    }

    fn honest_attempt(target: &Job, inputs: &[InputFile], platform: &Platform) -> Attempt {
        let manifest = build_manifest(inputs);
        let output = output_bytes_for(target, &manifest.digest, platform);
        let (bytes_out, bytes_back) = preflight_bytes(inputs, target);
        Attempt {
            bytes_out,
            bytes_back,
            transfer_out_ms: 30,
            queue_ms: 60,
            remote_compute_ms: target.remote_ms,
            transfer_back_ms: 30,
            verify_ms: VERIFY_MS,
            reported_output_digest: sha256_hex(&output),
            output_bytes: output,
            received_input_digest: Some(manifest.digest),
            failure: None,
        }
    }

    #[test]
    fn provenance_records_worker_digests_and_phase_times_when_verified() {
        let target = job();
        let inputs = inputs();
        let platform = linux_arm64();
        let w = worker("linux-a", platform.clone());
        let attempt = honest_attempt(&target, &inputs, &platform);
        let provenance = settle_attempt(
            &target,
            &inputs,
            &local(),
            &w,
            Limits::default(),
            &Budget::default(),
            &attempt,
        );
        assert_eq!(provenance.route, "remote");
        assert_eq!(provenance.refusal, None);
        assert_eq!(provenance.worker, "linux-a");
        assert_eq!(provenance.worker_platform, "linux/arm64/node-22");
        assert_eq!(provenance.input_digest.len(), 64);
        assert_eq!(provenance.output_digest, provenance.local_output_digest);
        assert!(provenance.equivalent());
        assert!(provenance.bytes_out > MANIFEST_OVERHEAD_BYTES);
        assert!(provenance.bytes_back > 0);
        assert!(provenance.transfer_out_ms > 0);
        assert!(provenance.queue_ms > 0);
        assert!(provenance.remote_compute_ms > 0);
        assert!(provenance.transfer_back_ms > 0);
        assert!(provenance.verify_ms > 0);
        assert_eq!(
            provenance.total_ms,
            provenance.preflight_ms
                + provenance.transfer_out_ms
                + provenance.queue_ms
                + provenance.remote_compute_ms
                + provenance.transfer_back_ms
                + provenance.verify_ms
        );
        assert!(
            provenance.total_ms < target.local_ms,
            "an eligible job beats local"
        );
    }

    #[test]
    fn settle_attempt_refuses_tamper_failure_and_runtime_overrun_with_local_output() {
        let target = job();
        let inputs = inputs();
        let platform = linux_arm64();
        let w = worker("linux-a", platform.clone());
        let budget = Budget::default();

        let mut tampered_in = honest_attempt(&target, &inputs, &platform);
        tampered_in.failure = Some("input manifest digest mismatch".to_string());
        tampered_in.received_input_digest = Some(sha256_hex(b"different received bytes"));
        let p = settle_attempt(
            &target,
            &inputs,
            &local(),
            &w,
            Limits::default(),
            &budget,
            &tampered_in,
        );
        assert_eq!(
            (p.route, p.refusal),
            ("local-fallback", Some(DIGEST_MISMATCH_INPUT))
        );
        assert_eq!(p.output_digest, p.local_output_digest);
        assert!(
            p.local_compute_ms == target.local_ms,
            "the local run paid for the fallback"
        );

        let mut failed = honest_attempt(&target, &inputs, &platform);
        failed.failure = Some("worker failed".to_string());
        failed.received_input_digest = None;
        let p = settle_attempt(
            &target,
            &inputs,
            &local(),
            &w,
            Limits::default(),
            &budget,
            &failed,
        );
        assert_eq!(
            (p.route, p.refusal),
            ("local-fallback", Some(REMOTE_FAILURE))
        );
        assert_eq!(p.output_digest, p.local_output_digest);

        let mut tampered_out = honest_attempt(&target, &inputs, &platform);
        tampered_out.output_bytes[0] ^= 1;
        let p = settle_attempt(
            &target,
            &inputs,
            &local(),
            &w,
            Limits::default(),
            &budget,
            &tampered_out,
        );
        assert_eq!(
            (p.route, p.refusal),
            ("local-fallback", Some(DIGEST_MISMATCH_OUTPUT))
        );
        assert_eq!(p.output_digest, p.local_output_digest);

        let mut drifted = honest_attempt(&target, &inputs, &platform);
        drifted.output_bytes.push(b'!');
        drifted.reported_output_digest = sha256_hex(&drifted.output_bytes);
        let p = settle_attempt(
            &target,
            &inputs,
            &local(),
            &w,
            Limits::default(),
            &budget,
            &drifted,
        );
        assert_eq!(
            (p.route, p.refusal),
            ("local-fallback", Some(NON_EQUIVALENT_OUTPUT))
        );
        assert_eq!(p.output_digest, p.local_output_digest);

        // The pre-flight estimate fits, but the attempt took far longer than the limit.
        let mut overrun = honest_attempt(&target, &inputs, &platform);
        overrun.remote_compute_ms = 60_000;
        let limits = Limits {
            max_seconds: Some(40),
            ..Limits::default()
        };
        let p = settle_attempt(&target, &inputs, &local(), &w, limits, &budget, &overrun);
        assert_eq!(
            (p.route, p.refusal),
            ("local-fallback", Some(RUNTIME_TIME_LIMIT))
        );
        assert_eq!(p.output_digest, p.local_output_digest);
        assert!(p.total_ms > 60_000);
    }
}
