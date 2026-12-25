#!/usr/bin/env python3
"""HOST-106 (#106): eligibility and routing model for remote Linux workers.

Pure standard-library model with explicit inputs:

* **Data boundaries** -- every input path is classified (`public`, `private`, `secret`).
  Only `public` paths matching the remote allow-list leave the machine. A secret never
  leaves unless it is separately authorized for that exact path and content digest.
* **Platform compatibility** -- a remote worker must satisfy the job's OS, architecture and
  toolchain constraints. A platform-sensitive job never runs on another platform, because
  its output digest would not be equivalent to the local reference.
* **Trusted input transfer** -- the sender builds a manifest (path, size, SHA-256 per file
  plus a manifest digest). The receiver recomputes it from the bytes it received; the sender
  compares the receiver's report with its own. Tampered input is refused before execution.
  The output digest is verified locally against the bytes returned; a mismatch is rejected.
* **Cost limits** -- maximum bytes, seconds and requests. A pre-flight estimate over any
  limit refuses the remote route; the runtime time budget is enforced again after the
  attempt. Exceeding a limit falls back local.
* **Benefit** -- the estimated remote end-to-end time (preflight, transfer out, queue,
  compute, transfer back, verify) must beat the local one; otherwise local runs it.
* **Local fallback** -- every refusal, tamper or runtime failure ends with the job run on the
  local worker.
* **Result provenance** -- each job records the worker, route, named refusal, input digest,
  output digest, bytes and per-phase timings in milliseconds.
* **Equivalent outputs** -- the final output digest equals the local-only baseline digest.
* **Proof before enabling** -- routing stays off until a proof shows fallback, provenance and
  equivalence; with routing off every job runs local with the refusal `routing-not-proven`.

The local worker and the remote Linux workers are deterministic synthetic stand-ins. Nothing
here runs a real process, opens a socket or reads the real home.
"""

from __future__ import annotations

import fnmatch
import hashlib
import json
from dataclasses import dataclass, field
from typing import Dict, List, Optional, Sequence, Tuple

SCHEMA = "harness.host106.replay/v1"

# Named refusal reasons. Each one is a stable machine-readable code.
SECRET_LOCAL = "secret-local"
DATA_BOUNDARY = "data-boundary"
PLATFORM_INCOMPATIBLE = "platform-incompatible"
DIGEST_MISMATCH_INPUT = "digest-mismatch-input"
DIGEST_MISMATCH_OUTPUT = "digest-mismatch-output"
COST_LIMIT_BYTES = "cost-limit-bytes"
COST_LIMIT_TIME = "cost-limit-time"
COST_LIMIT_REQUESTS = "cost-limit-requests"
RUNTIME_TIME_LIMIT = "runtime-time-limit"
REMOTE_FAILURE = "remote-failure"
NO_REMOTE_WORKER = "no-remote-worker"
LOCAL_ONLY = "local-only"
BENEFIT_BELOW_LOCAL = "benefit-below-local"
NON_EQUIVALENT_OUTPUT = "non-equivalent-output"
ROUTING_NOT_PROVEN = "routing-not-proven"

REFUSALS = (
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
)

MANIFEST_OVERHEAD_BYTES = 256  # one JSON manifest header, fixed for determinism
PREFLIGHT_MS = 15  # hashing inputs and building the manifest locally
VERIFY_MS = 3  # receiving and hashing the returned output locally


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# --- inputs and data boundaries ---------------------------------------------------------------

SECRET_PATTERNS = (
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
)
PRIVATE_PATTERNS = (
    "private/**",
    "**/private/**",
    "pii/**",
    "**/pii/**",
    "local-only/**",
    "*.private",
    "*.internal",
)


def _clean(path: str) -> str:
    """Normalise a relative path: forward slashes and no leading `./` (never strip a dotfile)."""
    clean = path.replace("\\", "/")
    while clean.startswith("./"):
        clean = clean[2:]
    return clean.lstrip("/")


def classify_path(path: str) -> str:
    """Classify an input path: `secret`, `private` or `public`.

    Secret wins over private: a secret under a private directory is still a secret.
    """
    clean = _clean(path)
    for pattern in SECRET_PATTERNS:
        if fnmatch.fnmatch(clean, pattern) or fnmatch.fnmatch(clean.rsplit("/", 1)[-1], pattern):
            return "secret"
    for pattern in PRIVATE_PATTERNS:
        if fnmatch.fnmatch(clean, pattern):
            return "private"
    return "public"


@dataclass(frozen=True)
class InputFile:
    path: str
    data: bytes

    @property
    def size(self) -> int:
        return len(self.data)

    @property
    def digest(self) -> str:
        return sha256_hex(self.data)

    @property
    def classification(self) -> str:
        return classify_path(self.path)


@dataclass
class DataBoundary:
    """Explicit data boundary: what may leave the local machine.

    `allowed_paths` is an explicit allow-list of globs for `public` inputs; nothing is
    allowed by default. `secret_authorizations` maps a secret path to the exact content
    SHA-256 a human authorized for remote transfer; a changed secret is refused again.
    `private` paths never leave, authorized or not.
    """

    allowed_paths: Tuple[str, ...] = ()
    secret_authorizations: Dict[str, str] = field(default_factory=dict)

    def allows_public(self, path: str) -> bool:
        clean = _clean(path)
        return any(fnmatch.fnmatch(clean, pattern) for pattern in self.allowed_paths)

    def authorize_secret(self, path: str, data: bytes) -> None:
        """Separate, explicit authorization for one secret path and its exact content."""
        if classify_path(path) != "secret":
            raise ValueError("only a secret path needs secret authorization: %s" % path)
        self.secret_authorizations[path] = sha256_hex(data)

    def secret_authorized(self, path: str, data: bytes) -> bool:
        return self.secret_authorizations.get(path) == sha256_hex(data)

    def violations(self, inputs: Sequence[InputFile]) -> List[Tuple[str, str]]:
        """Named refusals for every input that may not leave, in input order."""
        out: List[Tuple[str, str]] = []
        for item in inputs:
            kind = item.classification
            if kind == "secret":
                if not self.secret_authorized(item.path, item.data):
                    out.append(
                        (
                            SECRET_LOCAL,
                            "%s is secret and not separately authorized for remote transfer"
                            % item.path,
                        )
                    )
            elif kind == "private":
                out.append((DATA_BOUNDARY, "%s is private data and never leaves this machine" % item.path))
            elif not self.allows_public(item.path):
                out.append(
                    (DATA_BOUNDARY, "%s is not on the remote allow-list" % item.path)
                )
        return out


def build_manifest(inputs: Sequence[InputFile]) -> dict:
    """The transfer manifest: path, size and SHA-256 only, never the bytes or values.

    Files are sorted by path so the digest does not depend on enumeration order.
    """
    ordered = sorted(inputs, key=lambda item: item.path)
    files = [{"path": item.path, "size": item.size, "sha256": item.digest} for item in ordered]
    canonical = json.dumps(files, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return {"files": files, "digest": sha256_hex(canonical)}


def manifest_digest_of_bytes(files: Sequence[Tuple[str, bytes]]) -> str:
    """What a receiver computes from the bytes it actually received."""
    manifest = build_manifest([InputFile(path, data) for path, data in files])
    return manifest["digest"]


# --- platform compatibility -------------------------------------------------------------------

@dataclass(frozen=True)
class Platform:
    os: str
    arch: str
    toolchain: str

    def label(self) -> str:
        return "%s/%s/%s" % (self.os, self.arch, self.toolchain)


@dataclass(frozen=True)
class Job:
    """One heavy job, with its platform needs and synthetic costs in milliseconds."""

    name: str
    local_ms: int
    remote_ms: int
    requires_os: Tuple[str, ...] = ("linux",)
    requires_arch: Optional[Tuple[str, ...]] = None
    requires_toolchain: Optional[Tuple[str, ...]] = None
    platform_sensitive: bool = False
    local_only: bool = False
    output_bytes: int = 4096

    def platform_problem(self, worker_platform: Platform, local_platform: Platform) -> Optional[str]:
        """Why this worker cannot run the job, or None when compatible."""
        if worker_platform.os not in self.requires_os:
            return "needs OS %s but worker is %s" % ("|".join(self.requires_os), worker_platform.os)
        if self.requires_arch is not None and worker_platform.arch not in self.requires_arch:
            return "needs arch %s but worker is %s" % (
                "|".join(self.requires_arch),
                worker_platform.arch,
            )
        if (
            self.requires_toolchain is not None
            and worker_platform.toolchain not in self.requires_toolchain
        ):
            return "needs toolchain %s but worker has %s" % (
                "|".join(self.requires_toolchain),
                worker_platform.toolchain,
            )
        if self.platform_sensitive and worker_platform != local_platform:
            return "platform-sensitive output needs %s, not %s" % (
                local_platform.label(),
                worker_platform.label(),
            )
        return None


# --- synthetic execution stand-ins ------------------------------------------------------------


def output_bytes_for(job: Job, input_digest: str, platform: Platform) -> bytes:
    """Deterministic synthetic output bytes for a job.

    A portable job's bytes are identical on every platform. A platform-sensitive job folds
    the executing platform in, so running it elsewhere gives a different digest and is
    refused before it runs.
    """
    material = "host106-output/v1\n%s\n%s\n" % (job.name, input_digest)
    if job.platform_sensitive:
        material += platform.label() + "\n"
    seed = hashlib.sha256(material.encode("utf-8")).digest()
    chunk = b"".join(hashlib.sha256(seed + bytes([i])).digest() for i in range(32))
    repeats = job.output_bytes // len(chunk) + 1
    return (chunk * repeats)[: job.output_bytes]


def local_result_digest(job: Job, inputs: Sequence[InputFile], platform: Platform) -> str:
    """The digest a local run produces: the equivalence reference for every job."""
    manifest = build_manifest(inputs)
    return sha256_hex(output_bytes_for(job, manifest["digest"], platform))


@dataclass
class Worker:
    name: str
    platform: Platform
    kind: str  # "local" or "remote"
    speed: float = 1.0  # remote compute multiplier relative to job.remote_ms
    queue_ms: int = 0
    rtt_ms: int = 0
    bandwidth_bytes_per_ms: int = 20_000  # 20 MB/s synthetic link
    unexpected_ms: int = 0  # runtime slowdown not visible to the pre-flight estimate
    available: bool = True
    fail: bool = False

    def transfer_out_ms(self, nbytes: int) -> int:
        return self.rtt_ms + (nbytes + self.bandwidth_bytes_per_ms - 1) // self.bandwidth_bytes_per_ms

    def transfer_back_ms(self, nbytes: int) -> int:
        return self.rtt_ms + (nbytes + self.bandwidth_bytes_per_ms - 1) // self.bandwidth_bytes_per_ms

    def compute_ms(self, job: Job) -> int:
        return int(round(job.remote_ms * self.speed))


def local_worker(platform: Optional[Platform] = None) -> Worker:
    return Worker(
        name="local",
        platform=platform or Platform("darwin", "arm64", "node-26"),
        kind="local",
    )


@dataclass
class Limits:
    """Cost limits for one routing session. Zero or None means the corresponding limit is off."""

    max_bytes: Optional[int] = None
    max_seconds: Optional[int] = None
    max_requests: Optional[int] = None


@dataclass
class Budget:
    """Requests already spent in this session; shared across jobs."""

    requests_used: int = 0
    bytes_sent: int = 0
    remote_ms: int = 0


@dataclass
class RemoteRun:
    """What a remote worker reports after one attempt."""

    ok: bool
    received_manifest_digest: Optional[str] = None
    output_bytes: Optional[bytes] = None
    reported_output_digest: Optional[str] = None
    bytes_out: int = 0
    bytes_back: int = 0
    queue_ms: int = 0
    compute_ms: int = 0
    transfer_out_ms: int = 0
    transfer_back_ms: int = 0
    error: Optional[str] = None
    executed: bool = False


@dataclass
class Tamper:
    """Fault injection used by tests to prove tamper refusal and fallback."""

    corrupt_input: bool = False  # one byte of a transferred input is flipped on the wire
    corrupt_output: bool = False  # the output bytes are altered after the digest is reported
    drifted_output: bool = False  # the worker produces self-consistent but different bytes
    fail: bool = False  # the worker fails without producing output


def remote_worker_run(
    worker: Worker, job: Job, inputs: Sequence[InputFile], tamper: Optional[Tamper] = None
) -> RemoteRun:
    """Synthetic remote execution: transfer in, verify digest, run, transfer out."""
    tamper = tamper or Tamper()
    sender_manifest = build_manifest(inputs)
    payload_bytes = sum(item.size for item in inputs)
    bytes_out = payload_bytes + MANIFEST_OVERHEAD_BYTES
    transfer_out_ms = worker.transfer_out_ms(bytes_out)
    queue_ms = worker.queue_ms
    compute_ms = worker.compute_ms(job)
    transfer_back_ms = worker.transfer_back_ms(job.output_bytes)

    if tamper.fail or worker.fail or not worker.available:
        return RemoteRun(
            ok=False,
            bytes_out=bytes_out,
            queue_ms=queue_ms,
            compute_ms=0,
            transfer_out_ms=transfer_out_ms,
            transfer_back_ms=0,
            error="worker failed" if (tamper.fail or worker.fail) else "worker unavailable",
            executed=False,
        )

    # The receiver sees the wire bytes; one flipped byte changes its manifest digest.
    received: List[Tuple[str, bytes]] = []
    for index, item in enumerate(inputs):
        data = bytearray(item.data)
        if tamper.corrupt_input and index == 0 and data:
            data[0] ^= 0x01
        received.append((item.path, bytes(data)))
    receiver_digest = manifest_digest_of_bytes(received)
    if receiver_digest != sender_manifest["digest"]:
        # Tampered input is refused on the receiver before anything executes.
        return RemoteRun(
            ok=False,
            received_manifest_digest=receiver_digest,
            bytes_out=bytes_out,
            queue_ms=queue_ms,
            compute_ms=0,
            transfer_out_ms=transfer_out_ms,
            transfer_back_ms=0,
            error="input manifest digest mismatch",
            executed=False,
        )

    output = output_bytes_for(job, sender_manifest["digest"], worker.platform)
    if tamper.drifted_output:
        # A worker whose environment differs in a way the compatibility matrix did not see
        # (toolchain patch, locale, generated timestamp): internally consistent, not equivalent.
        output = output + b"\n#environment drift\n"
    reported_digest = sha256_hex(output)
    if tamper.corrupt_output:
        changed = bytearray(output)
        changed[-1] ^= 0x01
        output = bytes(changed)
    return RemoteRun(
        ok=True,
        received_manifest_digest=receiver_digest,
        output_bytes=output,
        reported_output_digest=reported_digest,
        bytes_out=bytes_out,
        bytes_back=len(output),
        queue_ms=queue_ms,
        compute_ms=compute_ms + worker.unexpected_ms,
        transfer_out_ms=transfer_out_ms,
        transfer_back_ms=transfer_back_ms,
        executed=True,
    )


# --- provenance and results -------------------------------------------------------------------


@dataclass
class Provenance:
    """Everything needed to say where a result came from and why."""

    job: str
    route: str  # "remote" or "local-fallback" or "local"
    worker: str
    worker_platform: str
    refusal: Optional[str]
    refusal_detail: Optional[str]
    input_digest: str
    output_digest: str
    local_output_digest: str
    equivalent: bool
    bytes_out: int
    bytes_back: int
    preflight_ms: int
    transfer_out_ms: int
    queue_ms: int
    remote_compute_ms: int
    local_compute_ms: int
    compute_ms: int
    transfer_back_ms: int
    verify_ms: int
    total_ms: int

    def as_dict(self) -> dict:
        return {
            "job": self.job,
            "route": self.route,
            "worker": self.worker,
            "worker_platform": self.worker_platform,
            "refusal": self.refusal,
            "refusal_detail": self.refusal_detail,
            "input_digest": self.input_digest,
            "output_digest": self.output_digest,
            "local_output_digest": self.local_output_digest,
            "equivalent": self.equivalent,
            "bytes_out": self.bytes_out,
            "bytes_back": self.bytes_back,
            "preflight_ms": self.preflight_ms,
            "transfer_out_ms": self.transfer_out_ms,
            "queue_ms": self.queue_ms,
            "remote_compute_ms": self.remote_compute_ms,
            "local_compute_ms": self.local_compute_ms,
            "compute_ms": self.compute_ms,
            "transfer_back_ms": self.transfer_back_ms,
            "verify_ms": self.verify_ms,
            "total_ms": self.total_ms,
        }


@dataclass
class Result:
    job: str
    route: str  # "remote" | "local-fallback" | "local"
    worker: str
    refusal: Optional[str]
    output_digest: str
    local_output_digest: str
    total_ms: int
    provenance: Provenance

    @property
    def equivalent(self) -> bool:
        return self.output_digest == self.local_output_digest

    def as_dict(self) -> dict:
        out = self.provenance.as_dict()
        out["equivalent"] = self.equivalent
        return out


# --- eligibility, cost limits and routing -----------------------------------------------------


@dataclass
class Decision:
    """Where a job runs and, when it is refused remote routing, why."""

    route: str  # "remote" | "local-fallback" | "local"
    worker: Optional[Worker]
    refusal: Optional[str]
    detail: Optional[str]
    estimated_ms: int
    attempt: bool  # whether a remote request may be sent


def _local_decision(route: str, refusal: Optional[str], detail: Optional[str], local_ms: int) -> Decision:
    return Decision(route=route, worker=None, refusal=refusal, detail=detail, estimated_ms=local_ms, attempt=False)


def preflight_bytes(inputs: Sequence[InputFile], job: Job) -> Tuple[int, int]:
    """(bytes out, bytes back) for one transfer: payload + manifest, and the returned output."""
    return sum(item.size for item in inputs) + MANIFEST_OVERHEAD_BYTES, job.output_bytes


def estimate_ms(worker: Worker, job: Job, inputs: Sequence[InputFile]) -> int:
    """Estimated remote end-to-end time: everything the local-only run avoids paying."""
    bytes_out, bytes_back = preflight_bytes(inputs, job)
    return (
        PREFLIGHT_MS
        + worker.transfer_out_ms(bytes_out)
        + worker.queue_ms
        + worker.compute_ms(job)
        + worker.transfer_back_ms(bytes_back)
        + VERIFY_MS
    )


def decide(
    job: Job,
    inputs: Sequence[InputFile],
    boundary: DataBoundary,
    local_platform: Platform,
    workers: Sequence[Worker],
    limits: Limits,
    budget: Budget,
    routing_proven: bool,
) -> Decision:
    """Eligibility and routing decision for one job.

    Checks run in this order; the first refusal names the reason:
    local-only job, routing not proven, data boundary, platform, cost limits, benefit.
    """
    if job.local_only:
        return _local_decision("local", LOCAL_ONLY, "job is marked local-only", job.local_ms)
    if not routing_proven:
        return _local_decision(
            "local", ROUTING_NOT_PROVEN, "routing is disabled until the proof passes", job.local_ms
        )

    violations = boundary.violations(inputs)
    secrets = [v for v in violations if v[0] == SECRET_LOCAL]
    if secrets:
        return _local_decision("local-fallback", secrets[0][0], secrets[0][1], job.local_ms)
    others = [v for v in violations if v[0] == DATA_BOUNDARY]
    if others:
        return _local_decision("local-fallback", others[0][0], others[0][1], job.local_ms)

    remotes = [worker for worker in workers if worker.kind == "remote" and worker.available]
    if not remotes:
        return _local_decision("local-fallback", NO_REMOTE_WORKER, "no available remote worker", job.local_ms)

    compatible: List[Tuple[int, str, Worker]] = []
    problems: List[str] = []
    for worker in remotes:
        problem = job.platform_problem(worker.platform, local_platform)
        if problem is None:
            compatible.append((estimate_ms(worker, job, inputs), worker.name, worker))
        else:
            problems.append("%s: %s" % (worker.name, problem))
    if not compatible:
        return _local_decision(
            "local-fallback",
            PLATFORM_INCOMPATIBLE,
            "; ".join(problems),
            job.local_ms,
        )
    compatible.sort(key=lambda row: (row[0], row[1]))
    estimate, _name, chosen = compatible[0]

    bytes_out, bytes_back = preflight_bytes(inputs, job)
    if limits.max_requests is not None and budget.requests_used + 1 > limits.max_requests:
        return _local_decision(
            "local-fallback",
            COST_LIMIT_REQUESTS,
            "request %d exceeds limit %d" % (budget.requests_used + 1, limits.max_requests),
            job.local_ms,
        )
    if limits.max_bytes is not None and budget.bytes_sent + bytes_out + bytes_back > limits.max_bytes:
        return _local_decision(
            "local-fallback",
            COST_LIMIT_BYTES,
            "%d bytes in+out exceeds limit of %d bytes" % (bytes_out + bytes_back, limits.max_bytes),
            job.local_ms,
        )
    if limits.max_seconds is not None and budget.remote_ms + estimate > limits.max_seconds * 1000:
        return _local_decision(
            "local-fallback",
            COST_LIMIT_TIME,
            "estimated %d ms exceeds limit of %d ms" % (estimate, limits.max_seconds * 1000),
            job.local_ms,
        )
    if estimate >= job.local_ms:
        return _local_decision(
            "local-fallback",
            BENEFIT_BELOW_LOCAL,
            "remote estimate %d ms is not faster than local %d ms" % (estimate, job.local_ms),
            job.local_ms,
        )
    return Decision(route="remote", worker=chosen, refusal=None, detail=None, estimated_ms=estimate, attempt=True)


def _provenance(
    job: Job,
    route: str,
    worker: str,
    platform: Platform,
    refusal: Optional[str],
    detail: Optional[str],
    input_digest: str,
    output_digest: str,
    local_digest: str,
    bytes_out: int,
    bytes_back: int,
    preflight_ms: int,
    transfer_out_ms: int,
    queue_ms: int,
    remote_compute_ms: int,
    local_compute_ms: int,
    transfer_back_ms: int,
    verify_ms: int,
    total_ms: int,
) -> Provenance:
    return Provenance(
        job=job.name,
        route=route,
        worker=worker,
        worker_platform=platform.label(),
        refusal=refusal,
        refusal_detail=detail,
        input_digest=input_digest,
        output_digest=output_digest,
        local_output_digest=local_digest,
        equivalent=output_digest == local_digest,
        bytes_out=bytes_out,
        bytes_back=bytes_back,
        preflight_ms=preflight_ms,
        transfer_out_ms=transfer_out_ms,
        queue_ms=queue_ms,
        remote_compute_ms=remote_compute_ms,
        local_compute_ms=local_compute_ms,
        compute_ms=remote_compute_ms + local_compute_ms,
        transfer_back_ms=transfer_back_ms,
        verify_ms=verify_ms,
        total_ms=total_ms,
    )


def run_local(job: Job, inputs: Sequence[InputFile], local_platform: Platform) -> Result:
    """The local-only baseline: always available, always the equivalence reference."""
    manifest = build_manifest(inputs)
    digest = local_result_digest(job, inputs, local_platform)
    provenance = _provenance(
        job=job,
        route="local",
        worker="local",
        platform=local_platform,
        refusal=None,
        detail=None,
        input_digest=manifest["digest"],
        output_digest=digest,
        local_digest=digest,
        bytes_out=0,
        bytes_back=0,
        preflight_ms=0,
        transfer_out_ms=0,
        queue_ms=0,
        remote_compute_ms=0,
        local_compute_ms=job.local_ms,
        transfer_back_ms=0,
        verify_ms=0,
        total_ms=job.local_ms,
    )
    return Result(
        job=job.name,
        route="local",
        worker="local",
        refusal=None,
        output_digest=digest,
        local_output_digest=digest,
        total_ms=job.local_ms,
        provenance=provenance,
    )


def route_job(
    job: Job,
    inputs: Sequence[InputFile],
    boundary: DataBoundary,
    local_platform: Platform,
    workers: Sequence[Worker],
    limits: Limits,
    budget: Budget,
    routing_proven: bool = True,
    tamper: Optional[Tamper] = None,
    local_ms_override: Optional[int] = None,
) -> Result:
    """Run one job on the remote worker when eligible, otherwise fall back to local.

    Local fallback is always attempted and always produces the equivalence reference.
    A remote attempt that is refused after the bytes moved still pays its time, and the
    fallback total includes it; provenance keeps that cost visible.
    """
    manifest = build_manifest(inputs)
    local_digest = local_result_digest(job, inputs, local_platform)
    local_ms = local_ms_override if local_ms_override is not None else job.local_ms
    decision = decide(job, inputs, boundary, local_platform, workers, limits, budget, routing_proven)
    if not decision.attempt or decision.worker is None:
        route = "local" if decision.refusal in (LOCAL_ONLY, ROUTING_NOT_PROVEN) else "local-fallback"
        provenance = _provenance(
            job=job,
            route=route,
            worker="local",
            platform=local_platform,
            refusal=decision.refusal,
            detail=decision.detail,
            input_digest=manifest["digest"],
            output_digest=local_digest,
            local_digest=local_digest,
            bytes_out=0,
            bytes_back=0,
            preflight_ms=0,
            transfer_out_ms=0,
            queue_ms=0,
            remote_compute_ms=0,
            local_compute_ms=local_ms,
            transfer_back_ms=0,
            verify_ms=0,
            total_ms=local_ms,
        )
        return Result(
            job=job.name,
            route=route,
            worker="local",
            refusal=decision.refusal,
            output_digest=local_digest,
            local_output_digest=local_digest,
            total_ms=local_ms,
            provenance=provenance,
        )

    worker = decision.worker
    budget.requests_used += 1
    budget.bytes_sent += preflight_bytes(inputs, job)[0]
    attempt = remote_worker_run(worker, job, inputs, tamper)

    def fallback(refusal: str, detail: str) -> Result:
        attempt_total = (
            PREFLIGHT_MS
            + attempt.transfer_out_ms
            + attempt.queue_ms
            + attempt.compute_ms
            + attempt.transfer_back_ms
        )
        verify_ms = VERIFY_MS if attempt.ok else 0
        total_ms = attempt_total + verify_ms + local_ms
        provenance = _provenance(
            job=job,
            route="local-fallback",
            worker="local",
            platform=local_platform,
            refusal=refusal,
            detail=detail,
            input_digest=manifest["digest"],
            output_digest=local_digest,
            local_digest=local_digest,
            bytes_out=attempt.bytes_out,
            bytes_back=attempt.bytes_back,
            preflight_ms=PREFLIGHT_MS,
            transfer_out_ms=attempt.transfer_out_ms,
            queue_ms=attempt.queue_ms,
            remote_compute_ms=attempt.compute_ms,
            local_compute_ms=local_ms,
            transfer_back_ms=attempt.transfer_back_ms,
            verify_ms=verify_ms,
            total_ms=total_ms,
        )
        return Result(
            job=job.name,
            route="local-fallback",
            worker="local",
            refusal=refusal,
            output_digest=local_digest,
            local_output_digest=local_digest,
            total_ms=total_ms,
            provenance=provenance,
        )

    if not attempt.ok:
        if attempt.received_manifest_digest is not None and attempt.received_manifest_digest != manifest["digest"]:
            return fallback(
                DIGEST_MISMATCH_INPUT,
                "receiver manifest digest %s differs from sender %s; refused before execution"
                % (attempt.received_manifest_digest, manifest["digest"]),
            )
        if attempt.error == "input manifest digest mismatch":
            return fallback(
                DIGEST_MISMATCH_INPUT,
                "receiver manifest digest differs from sender %s; refused before execution"
                % manifest["digest"],
            )
        return fallback(REMOTE_FAILURE, attempt.error or "remote worker failed")

    received_digest = sha256_hex(attempt.output_bytes)
    if received_digest != attempt.reported_output_digest:
        return fallback(
            DIGEST_MISMATCH_OUTPUT,
            "received output digest %s differs from reported %s"
            % (received_digest, attempt.reported_output_digest),
        )
    attempt_total = (
        PREFLIGHT_MS
        + attempt.transfer_out_ms
        + attempt.queue_ms
        + attempt.compute_ms
        + attempt.transfer_back_ms
        + VERIFY_MS
    )
    budget.remote_ms += attempt_total
    if limits.max_seconds is not None and budget.remote_ms > limits.max_seconds * 1000:
        return fallback(
            RUNTIME_TIME_LIMIT,
            "actual %d ms (session %d ms) exceeds limit of %d ms"
            % (attempt_total, budget.remote_ms, limits.max_seconds * 1000),
        )
    if received_digest != local_digest:
        return fallback(
            NON_EQUIVALENT_OUTPUT,
            "remote output %s is not the local output %s" % (received_digest, local_digest),
        )

    provenance = _provenance(
        job=job,
        route="remote",
        worker=worker.name,
        platform=worker.platform,
        refusal=None,
        detail=None,
        input_digest=manifest["digest"],
        output_digest=received_digest,
        local_digest=local_digest,
        bytes_out=attempt.bytes_out,
        bytes_back=attempt.bytes_back,
        preflight_ms=PREFLIGHT_MS,
        transfer_out_ms=attempt.transfer_out_ms,
        queue_ms=attempt.queue_ms,
        remote_compute_ms=attempt.compute_ms,
        local_compute_ms=0,
        transfer_back_ms=attempt.transfer_back_ms,
        verify_ms=VERIFY_MS,
        total_ms=attempt_total,
    )
    return Result(
        job=job.name,
        route="remote",
        worker=worker.name,
        refusal=None,
        output_digest=received_digest,
        local_output_digest=local_digest,
        total_ms=attempt_total,
        provenance=provenance,
    )
