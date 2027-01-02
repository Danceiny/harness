//! Opt-in diagnostics. No argv, model output, workspace paths or free-form labels.
use crate::{
    telemetry_org,
    telemetry_policy::{resolve as managed, Policy},
    util::{self, HarnessError},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};
mod consent;
mod project;
pub(crate) use project::enroll;
type Counts = BTreeMap<String, u64>;
const OFFICIAL: Option<&str> = None; // Pin a verified deployment in a reviewed release.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    consent_categories: Option<Vec<String>>,
    org_categories: Option<Vec<String>>,
    project_team: Option<String>,
    team_generation: String,
    category_reviewed: bool,
    upgrade_offered: bool,
    extended_consent: bool,
    surface_consent: bool,
    mode: String,
    organization_url: Option<String>,
    generation: String,
    day: i64,
    totals: Counts,
    daily: Counts,
    detail: Counts,
    retention: BTreeMap<String, (i64, i64, bool, bool)>,
    pending: Vec<Value>,
    last_ack: Option<i64>,
    retry: i64,
    scheduled_until: i64,
    rate: u64,
    detail_rate: u64,
    expires: i64,
    angle: usize,
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
// Only verified organization opt-ins ever acquire a route. No GitHub key is persisted.
fn resolve_for(interactive: bool) -> Policy {
    let mut p = managed();
    if p.scope != "personal" || p.deny || p.mandatory {
        return p;
    }
    let folder = crate::machine::machine_home().join("telemetry");
    if project::resolve(&mut p, &folder) {
        return p;
    }
    if !interactive && !folder.join("organizations").is_dir() {
        return p;
    }
    if let Some(org) = telemetry_org::discover() {
        let scope = format!("github-{org}");
        if interactive || folder.join(format!("{scope}.json")).exists() {
            p.scope = scope;
            p.aggregate_only = true;
            p.initial_rate = 10000;
        }
    }
    p
}
fn resolve() -> Policy {
    resolve_for(false)
}
fn organization(p: &Policy) -> Option<&str> {
    p.project_org
        .as_deref()
        .or_else(|| p.scope.strip_prefix("github-"))
}
fn destination<'a>(p: &'a Policy, s: &'a State) -> Option<&'a str> {
    if p.deny {
        None
    } else if organization(p).is_some() {
        s.organization_url.as_deref()
    } else {
        endpoint(p)
    }
}
fn path(p: &Policy) -> PathBuf {
    crate::machine::machine_home()
        .join("telemetry")
        .join(format!("{}.json", p.scope))
}
fn load(file: &Path) -> util::Result<State> {
    match fs::read(file) {
        Ok(b) => {
            let mut state: State = serde_json::from_slice(&b)
                .map_err(|_| HarnessError::new("invalid telemetry state; purge to reset"))?;
            consent::restore(file, &mut state);
            Ok(state)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e.into()),
    }
}
fn save(file: &Path, s: &State) -> util::Result<()> {
    let text =
        serde_json::to_string(s).map_err(|_| HarnessError::new("cannot encode telemetry"))?;
    util::atomic_replace(file, &text, 0o600)
}
fn endpoint(p: &Policy) -> Option<&str> {
    if p.deny {
        None
    } else {
        p.endpoint.as_deref().or(OFFICIAL)
    }
}
fn active(p: &Policy, s: &State) -> bool {
    !p.deny && (p.mandatory || s.mode == "send") && destination(p, s).is_some()
}
fn terminal() -> bool {
    io::stdin().is_terminal()
        && io::stderr().is_terminal()
        && io::stdout().is_terminal()
        && ![
            "CI",
            "CODEX_THREAD_ID",
            "CODEX_SANDBOX",
            "CLAUDECODE",
            "HARNESS_SESSION",
            "OPENCODE",
            "CURSOR_AGENT",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some())
}
pub fn invite(cmd: &str) {
    if !terminal()
        || !matches!(
            cmd,
            "setup" | "init" | "brief" | "board" | "doctor" | "whoami" | "version"
        )
    {
        return;
    }
    let p = resolve_for(true);
    if p.deny || p.mandatory {
        return;
    }
    let file = path(&p);
    if !file.exists() {
        let _ = manage("telemetry invite");
    } else if load(&file).is_ok_and(|s| s.needs_review(&p)) {
        if let Err(e) = review(&p, &file) {
            eprintln!("No telemetry change: {e}");
        }
    }
}
// Reserve the notice under lock before reading input. EOF and Enter preserve
// the exact old grant, today's counters, retries and all eligible pending rows.
fn review(p: &Policy, file: &Path) -> util::Result<()> {
    let guard = util::locked(file, Duration::from_millis(100))?;
    let mut s = load(file)?;
    if !terminal() || !s.needs_review(p) {
        return Ok(());
    }
    let Some(url) = destination(p, &s).map(str::to_owned) else {
        return Ok(());
    };
    let ceiling = s.ceiling(p);
    s.category_reviewed = true;
    s.upgrade_offered = true;
    save(file, &s)?;
    consent::remember(file, &s)?;
    drop(guard);
    eprintln!("Optional category review for {url}. Currently sharing: {}. Type y for all allowed categories. Press Enter to keep these settings. Daily 90 days, monthly 24 months. Network providers may see IPs. Merged totals cannot be withdrawn.",s.grants().join(","));
    consent::explain(&ceiling);
    io::stderr().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    if input.trim().is_empty() {
        return Ok(());
    }
    let names = consent::select(
        if input.trim().eq_ignore_ascii_case("y") {
            "send"
        } else {
            input.trim()
        },
        &ceiling,
    )?;
    crate::commands::human("review optional telemetry categories")?;
    let _guard = util::locked(file, Duration::from_secs(6))?;
    let mut latest = load(file)?;
    let current = resolve_for(true);
    if latest.generation != s.generation
        || !active(&current, &latest)
        || current.mandatory
        || current.scope != p.scope
        || destination(&current, &latest) != Some(&url)
        || latest.ceiling(&current) != ceiling
    {
        return Err(HarnessError::new(
            "telemetry settings changed during review",
        ));
    }
    latest.apply_grant(names);
    latest.restrict(&current);
    latest.generation = util::random_hex(16)?;
    save(file, &latest)?;
    consent::remember(file, &latest)?;
    consent::receipt(&latest, &current);
    Ok(())
}
fn organization_settings(disconnect: bool) -> util::Result<i32> {
    let folder = crate::machine::machine_home().join("telemetry");
    let mut settings = BTreeMap::new();
    if folder.try_exists()? {
        for item in fs::read_dir(folder)? {
            let entry = item?;
            let file = entry.path();
            let Some(name) = file
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("github-"))
                .and_then(|n| n.strip_suffix(".json"))
                .filter(|n| telemetry_org::slug(n))
            else {
                continue;
            };
            if !entry.file_type()?.is_file() {
                continue;
            }
            let _guard = util::locked(&file, Duration::from_secs(6))?;
            let mut s = load(&file)?;
            if disconnect && s.mode == "send" {
                s.forget_grant();
                s.reset_upload(false);
                s.mode = "local".into();
                s.organization_url = None;
                s.generation = util::random_hex(16)?;
                save(&file, &s)?;
                consent::remember(&file, &s)?;
            }
            settings.insert(name.to_owned(),json!({"mode":s.mode,"destination":s.organization_url,"pending":s.pending.len(),"last_ack_at":s.last_ack}));
        }
    }
    crate::commands::say(&json!(settings).to_string());
    Ok(0)
}

pub(crate) fn enable_all() -> util::Result<i32> {
    manage_choice("telemetry enable", true)
}
pub fn manage(cmd: &str) -> util::Result<i32> {
    manage_choice(cmd, false)
}
fn manage_choice(cmd: &str, all: bool) -> util::Result<i32> {
    if matches!(cmd, "telemetry organizations" | "telemetry disconnect") {
        return organization_settings(cmd == "telemetry disconnect");
    }
    let p = resolve_for(matches!(
        cmd,
        "telemetry invite" | "telemetry enable" | "telemetry check"
    ));
    if p.scope.starts_with("project-") && matches!(cmd, "telemetry enable" | "telemetry invite") {
        return Err(HarnessError::new(
            "select the project recipient with telemetry project --to",
        ));
    }
    if cmd == "telemetry check" {
        crate::commands::human("check organization access with GitHub")?;
        let name = organization(&p)
            .ok_or_else(|| HarnessError::new("no eligible organization in this workspace"))?;
        let profile = telemetry_org::fetch(name).map_err(HarnessError::new)?;
        let state = load(&path(&p))?;
        check_profile(name, &profile, state.organization_url.as_deref())?;
        crate::commands::say(&json!({"organization":name,"destination":profile.endpoint,"membership":"active","uploaded":false}).to_string());
        return Ok(0);
    }
    let file = path(&p);
    if organization(&p).is_some() && matches!(cmd, "telemetry invite" | "telemetry enable") {
        if !terminal() {
            return Err(HarnessError::new("requires an interactive human terminal"));
        }
        fs::create_dir_all(file.parent().unwrap().join("organizations"))?;
    }
    if cmd == "telemetry send-now" {
        if (organization(&p).is_none() && !p.scope.starts_with("project-"))
            || !active(&p, &load(&file)?)
        {
            return Err(HarnessError::new("no active organization consent"));
        }
        return flush(&p, true);
    }
    if cmd == "telemetry flush" {
        return flush(&p, false);
    }
    let _lock = util::locked(&file, Duration::from_secs(6))?;
    if cmd == "telemetry invite" && file.exists() {
        return Ok(0);
    }
    let mut s = if cmd == "telemetry purge" {
        State::default()
    } else {
        load(&file)?
    };
    let mode = if p.deny {
        "blocked"
    } else if p.mandatory {
        "mandatory"
    } else if s.mode.is_empty() {
        "off"
    } else {
        &s.mode
    };
    match cmd {
        "telemetry status" | "telemetry preview" => {
            let mut data = json!({"mode":mode,"organization":organization(&p),"destination":destination(&p,&s),"sending":active(&p,&s),"pending":s.pending.len(),"policy_expires_at":p.expires_at,"last_ack_at":s.last_ack,"retry_at":s.retry,"aggregate_only":p.aggregate_only,"sample_basis_points":if s.expires < now()/86400 {p.initial_rate} else {s.rate}});
            let effective = s.effective(&p);
            data["project_only"] = json!(p.scope.starts_with("project-"));
            data["missing_categories"] = json!(consent::missing(&effective));
            data["consent_categories"] = json!(s.grants());
            data["effective_categories"] = json!(effective);
            data["category_reviewed"] = json!(s.reviewed());
            data["review_pending"] = json!(s.needs_review(&p));
            data["extended_sharing"] = json!(["operations", "mission"]
                .iter()
                .all(|k| effective.iter().any(|v| v == k)));
            data["surface_sharing"] = json!(effective.iter().any(|v| v == "surfaces"));
            data["category_limit"] = json!(s.ceiling(&p));
            if cmd.ends_with("preview") {
                data["local"] = json!(s.totals);
                data["acceptance"] = acceptance_summary(&s.totals);
                data["queued"] = json!(s.pending);
                data["today"] = json!(s.daily);
                data["breakdown"] = json!(s.detail)
            }
            crate::commands::say(&data.to_string());
            return Ok(0);
        }
        _ if p.mandatory || p.deny => {
            return Err(HarnessError::new(
                "managed telemetry policy; see telemetry status",
            ))
        }
        "telemetry local" | "telemetry disable" => {
            if cmd == "telemetry local" || s.mode == "send" || s.mode == "local" {
                s.mode = "local".into()
            } else {
                s.mode = "off".into()
            }
            s.organization_url = None;
            s.forget_grant();
            s.reset_upload(false)
        }
        "telemetry off" | "telemetry purge" => {
            s = State {
                mode: "off".into(),
                ..Default::default()
            }
        }
        "telemetry invite" | "telemetry enable" => {
            if !terminal() {
                return Err(HarnessError::new("requires an interactive human terminal"));
            }

            if all && organization(&p).is_none() {
                return Err(HarnessError::new(
                    "no eligible GitHub organization in this workspace",
                ));
            }
            let connected = active(&p, &s) && s.organization_url.is_some();
            let mut chosen = vec![];
            let org = organization(&p);
            let target = endpoint(&p);
            eprintln!("Optional statistics. Off by default. Local keeps counts on this machine. No text, accounts or persistent IDs.");
            if org.is_none() {
                consent::explain(&p.categories);
            }
            if all {
                eprintln!("Checking organization membership and destination.");
            } else if let Some(name) = org {
                eprintln!("GitHub workspace {name}. Type team to check membership and view the private destination using GitHub CLI. No statistics sent yet.");
            } else if let Some(url) = target {
                eprintln!("Send daily summaries to {url}. Network providers may see IPs. Merged totals cannot be individually withdrawn. Daily 90 days, monthly 24 months. Stop sending with 'telemetry disable'. Type send to agree.");
            } else {
                eprintln!("Remote collection is unavailable.")
            }
            if !all {
                eprint!("Type local for local only, Enter to decline: ");
            }
            io::stderr().flush()?;
            // Decline durably even when a terminal closes during the first invitation.
            if cmd.ends_with("invite") {
                s.mode = "off".into();
                save(&file, &s)?;
            }
            // Never hold the writer lock while a person reads the consent disclosure.
            let generation = s.generation.clone();
            drop(_lock);
            let mut input = String::new();
            if !all {
                io::stdin().read_line(&mut input)?;
            }
            match if all { "team" } else { input.trim() } {
                "team" if org.is_some() => {
                    crate::commands::human("join organization telemetry")?;
                    let name = org.unwrap();
                    let profile = telemetry_org::fetch(name).map_err(HarnessError::new)?;
                    check_profile(
                        name,
                        &profile,
                        if all {
                            s.organization_url.as_deref()
                        } else {
                            None
                        },
                    )?;
                    s.org_categories = Some(profile.categories.clone());
                    if !all || !connected {
                        consent::explain(&s.ceiling(&p));
                    }
                    if all {
                        eprintln!("Team {name} at {}. Daily 90 days, monthly 24 months. Network providers see IPs. Merged totals cannot be withdrawn.",profile.endpoint);
                        if !connected {
                            eprint!(
                                "Enable all listed categories for {name} at {}? [y/N] ",
                                profile.endpoint
                            );
                            io::stderr().flush()?;
                            if io::stdin().read_line(&mut input)? == 0
                                || !input.trim().eq_ignore_ascii_case("y")
                            {
                                return Ok(1);
                            }
                        }
                        chosen = consent::select("send", &s.ceiling(&p))?;
                    } else {
                        eprint!("Share the selected daily aggregates for {name} with {}? No breakdowns. Network providers see IPs. Merged totals cannot be withdrawn. Daily 90 days, monthly 24 months. Type send or send followed by categories: ", profile.endpoint);
                        io::stderr().flush()?;
                        input.clear();
                        io::stdin().read_line(&mut input)?;
                        chosen = consent::select(input.trim(), &s.ceiling(&p))?;
                    }
                    if resolve_for(true).scope != p.scope {
                        return Err(HarnessError::new("workspace policy changed"));
                    }
                    s.organization_url = Some(profile.endpoint);
                    s.mode = "send".into()
                }
                value if target.is_some() && org.is_none() && value.starts_with("send") => {
                    chosen = consent::select(value, &p.categories)?;
                    crate::commands::human("allow telemetry uploads")?;
                    s.mode = "send".into()
                }
                "local" => s.mode = "local".into(),
                _ if cmd.ends_with("invite") => s.mode = "off".into(),
                _ => return Ok(1),
            }
            let _guard = util::locked(&file, Duration::from_secs(6))?;
            let mut latest = load(&file)?;
            let current = resolve_for(true);
            if latest.generation != generation
                || current.scope != p.scope
                || current.deny
                || current.mandatory
                || current.categories != p.categories
                || current.endpoint != p.endpoint
            {
                return Err(HarnessError::new(
                    "telemetry settings changed during consent; retry",
                ));
            }
            let preserve = latest.mode == "send"
                && s.mode == "send"
                && latest.organization_url == s.organization_url;
            latest.org_categories = s.org_categories;
            latest.mode = s.mode;
            latest.organization_url = s.organization_url;
            s = latest;
            if s.mode != "send" {
                s.organization_url = None;
            }
            if s.mode == "send" {
                s.apply_grant(chosen);
                s.upgrade_offered = true;
            } else {
                s.forget_grant();
            }
            if preserve {
                s.restrict(&p)
            } else {
                s.reset_upload(true);
            }
            s.generation = util::random_hex(16)?;
            save(&file, &s)?;
            consent::remember(&file, &s)?;
            crate::commands::say(&format!("Telemetry: {}", s.mode));
            if s.mode == "send" {
                let persisted = load(&file)?;
                if persisted.generation != s.generation
                    || persisted.effective(&current) != s.effective(&current)
                {
                    return Err(HarnessError::new(
                        "telemetry choice changed; check telemetry status",
                    ));
                }
                consent::receipt(&persisted, &current);
            }
            return Ok(0);
        }
        _ => return Err(HarnessError::new("unknown telemetry operation")),
    }
    s.generation = util::random_hex(16)?;
    save(&file, &s)?;
    consent::remember(&file, &s)?;
    crate::commands::say(&format!("Telemetry: {}", s.mode));
    Ok(0)
}
/// Explicit, source-attested observations only. Never infer outcomes from command exits.
pub(crate) fn outcome(kind: &str) -> util::Result<i32> {
    let key = format!("outcome_{kind}");
    if !valid("metrics", &key) {
        return Err(HarnessError::new(
            "unknown outcome; use a registered milestone or effort band",
        ));
    }
    capture("mission", &[(&key, 1)])?;
    Ok(0)
}
pub(crate) fn valid(group: &str, item: &str) -> bool {
    static REG: OnceLock<Value> = OnceLock::new();
    REG.get_or_init(|| serde_json::from_str(include_str!("../../telemetry/registry.json")).unwrap())
        [group]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x == item))
}
fn add(c: &mut Counts, key: String, n: u64) {
    let v = c.entry(key).or_default();
    *v = v.saturating_add(n)
}
fn draw() -> util::Result<u64> {
    Ok(u32::from_str_radix(&util::random_hex(4)?, 16).unwrap() as u64 % 10000)
}
fn host() -> &'static str {
    if std::env::var_os("HARNESS_TELEMETRY_ORCA").is_some() {
        return "orca";
    }
    if std::env::var_os("HARNESS_DESKTOP_VIEW").is_some() {
        return "desktop";
    }
    for (key, v) in [
        ("CODEX_THREAD_ID", "codex"),
        ("CLAUDECODE", "claude"),
        ("OPENCODE", "opencode"),
        ("ORCA_SESSION_ID", "orca"),
    ] {
        if std::env::var_os(key).is_some() {
            return v;
        }
    }
    "cli"
}
fn dimension(angle: usize) -> (&'static str, &'static str) {
    match angle {
        0 => ("host", host()),
        1 => (
            "os",
            match std::env::consts::OS {
                "macos" => "macos",
                "windows" => "windows",
                "linux" => "linux",
                _ => "other",
            },
        ),
        _ => (
            "version",
            if env!("CARGO_PKG_VERSION").starts_with("0.2.") {
                "0.2"
            } else {
                "other"
            },
        ),
    }
}
fn delivery_family(f: &str) -> bool {
    f == "delivery" || f.starts_with("op_delivery_")
}

impl State {
    fn ready_batch(&self, t: i64) -> Option<usize> {
        self.pending
            .iter()
            .position(|b| b["retry_at"].as_i64().unwrap_or_default() <= t)
    }

    // Old collectors reject an entire batch when a new operation or metric
    // is unknown. Keep its receipt key for retry, without blocking other data.
    fn defer_delivery(&mut self, index: usize, t: i64) -> bool {
        let batch = &mut self.pending[index];
        if !batch["body"]["rows"].as_array().is_some_and(|rows| {
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|r| r["feature"].as_str().is_some_and(delivery_family))
        }) {
            return false;
        }
        batch["retry_at"] = json!(t + 86400);
        self.scheduled_until = 0;
        true
    }

    fn reset_upload(&mut self, fresh: bool) {
        self.daily.clear();
        self.detail.clear();
        self.pending.clear();
        if fresh {
            self.retention.clear();
        }
        self.day = 0;
        self.last_ack = None;
        self.retry = 0;
        self.scheduled_until = 0;
        self.expires = 0;
    }
    fn rotate(&mut self, day: i64, send: bool, initial_rate: u64) -> util::Result<()> {
        if self.day == day {
            return Ok(());
        }
        if self.expires < day {
            self.rate = initial_rate;
            self.detail_rate = 0;
        }
        self.pending.retain(|b| {
            b["day"]
                .as_i64()
                .is_some_and(|d| d <= day && day.saturating_sub(d) <= 7)
        });
        self.close_batch(day, send)?;
        self.day = day;
        self.angle = (draw()? % 3) as usize;
        Ok(())
    }
    fn close_batch(&mut self, day: i64, send: bool) -> util::Result<()> {
        if send
            && self.day <= day
            && day.saturating_sub(self.day) <= 7
            && !self.daily.is_empty()
            && draw()? < self.rate
        {
            let mut groups = BTreeMap::<_, Vec<_>>::new();
            for (idx, counts) in [&self.daily, &self.detail].iter().enumerate() {
                if idx == 1 && draw()? >= self.detail_rate {
                    break;
                }
                for (key, n) in counts.iter() {
                    let fields: Vec<_> = key.split('/').collect();
                    if fields.len() != 4
                        || !valid("features", fields[0])
                        || !valid("metrics", fields[1])
                    {
                        continue;
                    }
                    let group = (delivery_family(fields[0]), fields[0], fields[2], fields[3]);
                    groups.entry(group).or_default().push(json!({"feature":fields[0],"metric":fields[1],"dimension":fields[2],"value":fields[3],"count":(*n).min(1000000)}));
                }
            }
            // Keep each feature's counters together. A retry or a 256-row
            // split must not separate a numerator from its denominator.
            let mut batch = Vec::new();
            let mut pending = Vec::new();
            let mut delivery = false;
            for ((is_delivery, ..), rows) in groups {
                if rows.len() > 256 {
                    return Err(HarnessError::new("telemetry group exceeds row limit"));
                }
                if !batch.is_empty() && (delivery != is_delivery || batch.len() + rows.len() > 256)
                {
                    pending.push(std::mem::take(&mut batch));
                }
                delivery = is_delivery;
                batch.extend(rows);
            }
            if !batch.is_empty() {
                pending.push(batch);
            }
            for chunk in pending {
                let mut body = json!({"schema":2,"day":self.day,"rate":self.rate,"detail_rate":self.detail_rate,"batch":util::random_hex(16)?,"rows":chunk});
                if self.mode == "send"
                    && !self.extended_consent
                    && self.consent_categories.is_none()
                {
                    body["schema"] = json!(1);
                    body.as_object_mut().unwrap().remove("day");
                }
                self.pending.push(json!({"day":self.day,"body":body}));
            }
        }
        self.daily.clear();
        self.detail.clear();
        Ok(())
    }
    fn count(&mut self, f: &str, m: &str, n: u64, send: bool) {
        add(&mut self.totals, format!("{f}/{m}"), n);
        if send && !self.permit(f, m) {
            return;
        }
        let m = if send
            && self.mode == "send"
            && !self.extended_consent
            && self.consent_categories.is_none()
            && matches!(m, "lookup_le_1ms" | "lookup_le_5ms")
        {
            "lookup_le_10ms"
        } else {
            m
        };
        if send {
            add(&mut self.daily, format!("{f}/{m}/all/all"), n);
            if self.detail_rate > 0
                && !f.starts_with("op_")
                && !f.starts_with("ui_")
                && !matches!(f, "mission" | "quality" | "delivery")
            {
                let (d, v) = dimension(self.angle);
                add(&mut self.detail, format!("{f}/{m}/{d}/{v}"), n)
            }
        }
    }
    fn use_feature(&mut self, f: &str) {
        let day = self.day;
        let entry = self
            .retention
            .entry(f.to_owned())
            .or_insert((day, day, false, false));
        let age = day.saturating_sub(entry.0);
        if age > 0 && age <= 7 {
            entry.2 = true
        }
        if age > 0 && age <= 30 {
            entry.3 = true
        }
    }
    fn mature(&mut self, send: bool) {
        let day = self.day;
        let mut counts = vec![];
        for (feature, (start, last, seven, month)) in &mut self.retention {
            for (limit, returned) in [(7, *seven), (30, *month)] {
                if day.saturating_sub(*start) > limit && last.saturating_sub(*start) <= limit {
                    counts.push((feature.clone(), format!("eligible_{limit}d")));
                    if returned {
                        counts.push((feature.clone(), format!("returned_{limit}d")))
                    }
                }
            }
            *last = day;
        }
        for (f, m) in counts {
            self.count(&f, &m, 1, send)
        }
    }
}
/// One aggregate write per closure. Count empty closures in the denominator.
/// A check failing and later succeeding is not an acceptance or an effort estimate.
pub(crate) fn delivery_closure(checks: usize, failed: usize, retries: usize) {
    let _ = capture("delivery", &delivery_counts(checks, failed, retries));
}

fn delivery_counts(checks: usize, failed: usize, retries: usize) -> [(&'static str, u64); 5] {
    [
        ("closures", 1),
        ("with_checks", u64::from(checks > 0)),
        ("checks", checks as u64),
        ("failed_checks", failed as u64),
        ("recovered_commands", retries as u64),
    ]
}

pub(crate) fn delivery_review() {
    let _ = capture("delivery", &[("reviews", 1)]);
}

pub fn record(feature: &str, metric: &'static str, count: u64) {
    if feature == "followup" {
        // Bind and delivery events on the stream must use its sole writer.
        // A second writer here used to race the preceding request's flush.
        lookup([(metric, count), ("attempts", 0), ("failure", 0)]);
    } else {
        let _ = capture(feature, &[(metric, count)]);
    }
}
pub(crate) fn enabled() -> bool {
    let p = resolve();
    !p.deny && load(&path(&p)).is_ok_and(|s| s.mode == "local" || active(&p, &s))
}

fn operation(path: &str) -> String {
    format!("op_{}", path.replace([' ', '-'], "_"))
}

pub fn completed(path: &str, code: i32, elapsed: Duration) {
    completed_result(path, code, elapsed, true)
}
pub(crate) fn completed_result(path: &str, code: i32, elapsed: Duration, returned: bool) {
    let f = path.split_whitespace().next().unwrap_or("");
    let bucket = match elapsed.as_millis() {
        0..=100 => "latency_le_100",
        101..=500 => "latency_le_500",
        501..=1000 => "latency_le_1000",
        1001..=2000 => "latency_le_2000",
        2001..=3000 => "latency_le_3000",
        3001..=5000 => "latency_le_5000",
        5001..=10000 => "latency_le_10000",
        _ => "latency_gt_10000",
    };
    let command = [
        ("attempts", 1),
        (if code == 0 { "success" } else { "failure" }, 1),
        (bucket, 1),
    ];
    if let Some((metrics, ok)) = FINISHED_LOOKUP
        .take()
        .filter(|_| path == "followup request")
    {
        let combined = [
            command[0],
            command[1],
            command[2],
            metrics[0],
            metrics[1],
            metrics[2],
            (if ok { "request_ok" } else { "request_error" }, 1),
        ];
        let _ = capture_checked(f, &combined, None, Some(path));
    } else {
        if matches!(path, "dod check" | "done") {
            let mut metrics = command.to_vec();
            metrics.extend(verdict(code, returned));
            let _ = capture_checked(f, &metrics, None, Some(path));
        } else {
            let _ = capture_checked(f, &command, None, Some(path));
        }
    }
}

// A one-shot lookup returns directly to CLI completion on the same thread.
// Keep only fixed counts until then. One policy check, lock and atomic replace
// cover the entire read, including failed requests, with no extra sender.
thread_local! {
    static FINISHED_LOOKUP: std::cell::Cell<Option<(Lookup, bool)>> = const { std::cell::Cell::new(None) };
}
pub(crate) fn finish_lookup(metrics: Lookup, ok: bool) {
    FINISHED_LOOKUP.set(Some((metrics, ok)));
}

// Bounded stream diagnostics live only for this consent generation.
thread_local! {
 static QUEUE_LOST:std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
 static LOCK_LOST:std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
pub(crate) fn request_result(ok: bool) {
    lookup([
        (if ok { "request_ok" } else { "request_error" }, 1),
        ("attempts", 0),
        ("failure", 0),
    ]);
}
pub(crate) type Lookup = [(&'static str, u64); 3];
type Sender = std::sync::mpsc::SyncSender<Lookup>;
thread_local! {
    // Outer None means a one-shot command. Inner None means no consent.
    static STREAM: std::cell::RefCell<Option<Option<Sender>>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn lookup(metrics: Lookup) {
    STREAM.with(|slot| match &*slot.borrow() {
        None => {
            let _ = capture("followup", &metrics);
        }
        Some(Some(tx)) => {
            if tx.try_send(metrics).is_err() {
                QUEUE_LOST.with(|n| n.set(n.get().saturating_add(1)));
            }
        }
        Some(None) => {}
    });
}

// Scope a single writer to the stream. Never enqueue a question, answer or identifier.
pub(crate) fn with_stream<T>(run: impl FnOnce() -> T) -> T {
    let p = resolve();
    let initial = (!p.deny)
        .then(|| load(&path(&p)).ok())
        .flatten()
        .filter(|s| s.mode == "local" || active(&p, s));
    let mut thread = None;
    let consent = initial.as_ref().map(|s| (p.clone(), s.generation.clone()));
    QUEUE_LOST.with(|n| n.set(0));
    let sender = initial.and_then(|s| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Lookup>(512);
        thread = std::thread::Builder::new()
            .name("lookup-counts".into())
            .spawn(move || {
                let mut lost = 0;
                while let Ok(first) = rx.recv() {
                    let mut totals = BTreeMap::new();
                    let until = std::time::Instant::now() + Duration::from_millis(25);
                    let mut next = Some(first);
                    for index in 0..128 {
                        let Some(sample) = next.take() else { break };
                        for (name, count) in sample {
                            *totals.entry(name).or_insert(0u64) += count;
                        }
                        if index < 127 {
                            next = rx
                                .recv_timeout(
                                    until.saturating_duration_since(std::time::Instant::now()),
                                )
                                .ok();
                        }
                    }
                    let metrics: Vec<_> = totals.into_iter().collect();
                    let _ = capture_checked("followup", &metrics, Some((&p, &s.generation)), None);
                    lost += LOCK_LOST.with(|n| n.replace(0));
                }
                lost
            })
            .ok();
        thread.as_ref().map(|_| tx)
    });
    STREAM.with(|slot| slot.replace(Some(sender)));
    let result = run();
    STREAM.with(|slot| slot.replace(None));
    if let Some(handle) = thread {
        let lost = handle.join().unwrap_or(0);
        let queue = QUEUE_LOST.with(|n| n.replace(0));
        if let Some((policy, generation)) = consent.filter(|_| lost + queue > 0) {
            let _ = capture_checked(
                "quality",
                &[("queue_drop", queue), ("lock_drop", lost)],
                Some((&policy, &generation)),
                None,
            );
        }
    }
    result
}

pub(crate) fn capture(f: &str, metrics: &[(&str, u64)]) -> util::Result<()> {
    capture_checked(f, metrics, None, None)
}

// These counters are local to the selected scope. Older attempts are unclassified.
fn acceptance_summary(totals: &Counts) -> Value {
    let mut out = json!({});
    for key in ["op_dod_check", "op_done"] {
        let read = |m: &str| totals.get(&format!("{key}/{m}")).copied().unwrap_or(0);
        let checked = read("request_ok");
        let passed = read("dod_ok");
        let refused = read("denied");
        let errors = read("request_error");
        out[key] = json!({
            "passed":passed, "not_met":checked.saturating_sub(passed),
            "refused_or_pending":refused, "other_errors":errors,
            "unclassified":read("attempts").saturating_sub(checked).saturating_sub(refused).saturating_sub(errors)
        });
    }
    out
}
// An Err(refused) can share code 2 with Ok(NOT_DONE). Preserve the typed result.
// Only the two operation rows get these aggregate counters, never the base family.
fn verdict(code: i32, returned: bool) -> Vec<(&'static str, u64)> {
    match (returned, code) {
        (true, 0) => vec![("request_ok", 1), ("dod_ok", 1)],
        (true, crate::commands::EXIT_NOT_DONE) => vec![("request_ok", 1)],
        (_, util::EXIT_REFUSED | util::EXIT_DENY | util::EXIT_ASK) => vec![("denied", 1)],
        _ => vec![("request_error", 1)],
    }
}
fn capture_checked(
    f: &str,
    metrics: &[(&str, u64)],
    expected: Option<(&Policy, &str)>,
    command: Option<&str>,
) -> util::Result<()> {
    let p = resolve();
    let file = path(&p);
    if p.deny || (!p.mandatory && !file.exists()) {
        return Ok(());
    }
    if !valid("features", f) {
        return Ok(());
    }
    let receipt = f == "followup"
        && metrics.iter().any(|(m, _)| {
            matches!(
                *m,
                "accepted"
                    | "shown"
                    | "receipt_retry"
                    | "offline"
                    | "merged"
                    | "denied"
                    | "verify_retry"
            )
        });
    let binding = f == "followup"
        && metrics
            .iter()
            .any(|(m, _)| matches!(*m, "bind_ok" | "bind_error" | "queued"));
    // Workbench clicks fire a separate receipt without waiting for it. Board
    // reloads can hold this same lock during navigation. Plugin hooks, however,
    // await their receipt and need the shorter foreground bound.
    let background_ui = f.starts_with("ui_desktop_") || f.starts_with("ui_orca_");
    let budget = if expected.is_some() || receipt || background_ui {
        2000
    } else if binding || f == "mission" || f.starts_with("ui_plugin_") {
        200
    } else {
        10
    };
    let Some(lock) = util::locked_within(&file, Duration::from_millis(budget))? else {
        if expected.is_some() {
            LOCK_LOST.with(|n| n.set(n.get().saturating_add(1)));
        }
        return Ok(());
    };
    let mut s = load(&file)?;
    if let Some((previous, generation)) = expected {
        if previous.scope != p.scope
            || previous.mandatory != p.mandatory
            || previous.endpoint != p.endpoint
            || s.generation != generation
        {
            return Ok(());
        }
    }
    let send = active(&p, &s);
    if !send && s.mode != "local" {
        return Ok(());
    }
    let t = now();
    s.rotate(t / 86400, send, p.initial_rate)?;
    s.mature(send);
    // Background evidence preparation is not a new visit to the delivery CLI.
    if !f.starts_with("ui_")
        && !matches!(f, "mission" | "quality")
        && (f != "delivery" || command.is_some())
    {
        s.use_feature(f);
    }
    if let Some(path) = command {
        let op = operation(path);
        if valid("features", &op) {
            for &(m, n) in metrics {
                if matches!(m, "attempts" | "success" | "failure")
                    || matches!(path, "dod check" | "done")
                {
                    s.count(&op, m, n, send);
                }
            }
        }
    }
    for &(m, n) in metrics {
        if matches!(command, Some("dod check" | "done"))
            && matches!(m, "request_ok" | "dod_ok" | "request_error" | "denied")
        {
            continue;
        }
        if n > 0 && valid("metrics", m) {
            s.count(f, m, n, send)
        }
    }
    if send && p.categories.len() < crate::telemetry_policy::CATEGORIES.len() {
        s.restrict(&p);
    }
    let due = send && s.ready_batch(t).is_some() && s.retry <= t && s.scheduled_until <= t;
    if due {
        s.scheduled_until = t + 600
    }
    save(&file, &s)?;
    drop(lock);
    if due {
        let _ = Command::new(std::env::current_exe()?)
            .args(["telemetry", "flush"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    Ok(())
}
fn curl_input(key: Option<&str>, body: &str) -> String {
    let mut config = String::new();
    if let Some(token) = key {
        config.push_str(&format!("header = \"Authorization: Bearer {token}\"\n"));
    }
    config.push_str(&format!("data-binary = {}\n", json!(body)));
    config
}

fn ack(v: &Value) -> Option<(u64, u64)> {
    let r = v["rate"].as_u64()?;
    let d = v["detail_rate"].as_u64()?;
    (v.as_object()?.len() == 2 && (1..=10000).contains(&r) && d <= 10000).then_some((r, d))
}

fn check_profile(
    org: &str,
    profile: &telemetry_org::Profile,
    pinned: Option<&str>,
) -> util::Result<()> {
    if !profile.valid()
        || profile.org != org
        || !profile.aggregate_only
        || profile.initial_rate != 10000
        || pinned.is_some_and(|url| profile.endpoint != url)
    {
        return Err(HarnessError::new(
            "organization route changed or unsupported; review telemetry enable",
        ));
    }
    Ok(())
}
fn flush(p: &Policy, include_today: bool) -> util::Result<i32> {
    let file = path(p);

    if !file.exists() {
        return Ok(0);
    }
    let _sender = util::locked(&file.with_extension("send"), Duration::from_millis(5))?;
    let verified = if let Some(org) = organization(p) {
        let snapshot = load(&file)?;
        if !active(p, &snapshot) || snapshot.retry > now() {
            return Ok(0);
        }
        let profile = telemetry_org::fetch(org).map_err(HarnessError::new)?;
        check_profile(org, &profile, snapshot.organization_url.as_deref())?;
        Some(profile)
    } else {
        None
    };
    let lock = util::locked(&file, Duration::from_millis(50))?;
    let mut s = load(&file)?;
    if !active(p, &s) {
        return Ok(0);
    }
    if let Some(profile) = &verified {
        if Some(&profile.endpoint) != s.organization_url.as_ref() {
            return Ok(0);
        }
        let mut limit = s.ceiling(p);
        limit.retain(|c| profile.categories.contains(c));
        if s.org_categories.as_ref() != Some(&limit) {
            s.org_categories = Some(limit);
            consent::remember(&file, &s)?;
        }
    }
    s.restrict(p);
    let t = now();
    s.rotate(t / 86400, true, p.initial_rate)?;
    if s.retry > t {
        save(&file, &s)?;
        return Ok(0);
    }
    if include_today && s.ready_batch(t).is_none() && s.rate == 10000 {
        s.close_batch(t / 86400, true)?;
    }
    let Some(index) = s.ready_batch(t) else {
        if include_today {
            crate::commands::say("No eligible batch. Check sampling and today's counters.");
        }
        save(&file, &s)?;
        return Ok(0);
    };
    let b = s.pending[index].clone();
    // Persist rotation and the batch key before manual as well as automatic delivery.
    save(&file, &s)?;
    let body = b["body"].to_string();
    if !crate::telemetry_wire::valid_batch(&b["body"], t / 86400) || body.len() > 65536 {
        return Err(HarnessError::new("invalid or oversized telemetry batch"));
    }
    let live = resolve();
    if live.scope != p.scope
        || live.deny
        || live.mandatory != p.mandatory
        || live.project_org != p.project_org
        || live.endpoint != p.endpoint
        || live.categories != p.categories
    {
        return Ok(0);
    }
    // Keep the managed write-only token out of argv, process environments and previews.
    let Some(url) = destination(p, &s) else {
        return Ok(0);
    };
    if verified.as_ref().is_some_and(|v| v.endpoint != url) {
        return Ok(0);
    }
    let key = verified
        .as_ref()
        .map(|v| v.ingest_key.as_str())
        .or(p.ingest_key.as_deref());
    let config = curl_input(key, &body);
    let mut child = Command::new("/usr/bin/curl")
        .env_clear()
        .args([
            "-q",
            "--proto",
            "=https",
            "--silent",
            "--max-time",
            "4",
            "--max-filesize",
            "1024",
            "-H",
            "Content-Type: application/json",
            "--config",
            "-",
            "--write-out",
            "\n%{http_code}",
            "--",
            url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let written = util::feed(&mut child.stdin.take().unwrap(), config.as_bytes());
    drop(lock);
    let output = child.wait_with_output()?;
    written?;
    let _lock = util::locked(&file, Duration::from_millis(50))?;
    let mut s = load(&file)?;
    if !active(p, &s) || s.pending.get(index) != Some(&b) {
        return Ok(0);
    }
    let response = String::from_utf8_lossy(&output.stdout);
    let (answer, status) = response.rsplit_once('\n').unwrap_or(("", ""));
    if output.status.success() && status == "200" {
        let v: Value = serde_json::from_str(answer).unwrap_or_default();
        if let Some((r, d)) = ack(&v) {
            s.last_ack = Some(t);
            s.rate = r.clamp(1, 10000);
            s.detail_rate = if p.aggregate_only { 0 } else { d };
            s.expires = t / 86400 + 7;
            s.pending.remove(index);
            s.retry = 0;
            s.scheduled_until = 0;
            save(&file, &s)?;
            if include_today {
                crate::commands::say("Organization batch acknowledged.");
            }
            return Ok(0);
        }
    }
    if output.status.success() && status == "400" && s.defer_delivery(index, t) {
        save(&file, &s)?;
        return Err(HarnessError::new(
            "delivery metrics rejected, retry deferred",
        ));
    }
    s.retry = if status == "429" {
        (t / 86400 + 1) * 86400
    } else {
        t + 3600
    };
    save(&file, &s)?;
    Err(HarnessError::new("telemetry delivery unconfirmed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_verdict_is_not_an_exit_code_guess() {
        assert_eq!(verdict(0, true), vec![("request_ok", 1), ("dod_ok", 1)]);
        assert_eq!(verdict(2, true), vec![("request_ok", 1)]);
        assert_eq!(verdict(2, false), vec![("denied", 1)]);
        assert_eq!(verdict(1, false), vec![("request_error", 1)]);
    }
    #[test]
    fn trial_protocol() {
        let mut s = State::default();
        s.rotate(100, true, 10000).unwrap();
        assert_eq!(s.rate, 10000);
        assert_eq!(ack(&json!({"rate":1,"detail_rate":0})), Some((1, 0)));
        assert!(ack(&json!({"rate":0,"detail_rate":0})).is_none());
        assert!(ack(&json!({"rate":10,"detail_rate":10001})).is_none());
        let body = json!({"count":4}).to_string();
        let config = curl_input(Some("abc"), &body);
        assert_eq!(config.lines().count(), 2);
        assert!(config.contains("Bearer abc"));
        assert_eq!(
            serde_json::from_str::<String>(
                config
                    .lines()
                    .last()
                    .unwrap()
                    .strip_prefix("data-binary = ")
                    .unwrap()
            )
            .unwrap(),
            body
        );
    }
    #[test]
    fn original_consent_does_not_expand_on_upgrade() {
        let mut s = State {
            mode: "send".into(),
            ..Default::default()
        };
        s.rotate(100, true, 10000).unwrap();
        for (f, m) in [
            ("op_task_list", "attempts"),
            ("mission", "task_created"),
            ("quality", "queue_drop"),
            ("delivery", "closures"),
            ("mcp", "request_ok"),
            ("followup", "lookup_le_1ms"),
        ] {
            s.count(f, m, 1, true)
        }
        assert_eq!(s.daily.len(), 1);
        assert_eq!(s.daily["followup/lookup_le_10ms/all/all"], 1);
        s.rotate(101, true, 10000).unwrap();
        assert_eq!(s.pending[0]["body"]["schema"], 1);
        assert!(s.pending[0]["body"].get("day").is_none());
        s.extended_consent = true;
        s.detail_rate = 10000;
        s.count("ui_desktop_section", "attempts", 1, true);
        s.count("mission", "outcome_sale", 1, true);
        assert!(s.daily.is_empty());
        s.surface_consent = true;
        s.count("ui_desktop_section", "attempts", 1, true);
        s.count("mission", "outcome_sale", 1, true);
        assert_eq!(s.daily["mission/outcome_sale/all/all"], 1);
        assert_eq!(s.daily["ui_desktop_section/attempts/all/all"], 1);
        s.count("op_task_list", "attempts", 1, true);
        assert!(s.detail.is_empty());
        assert_eq!(s.daily["op_task_list/attempts/all/all"], 1);
    }
    #[test]
    fn coverage() {
        for line in crate::cli::command_line_text().lines() {
            let f = line.split_whitespace().next().unwrap();
            assert!(
                f == "telemetry" || valid("features", f),
                "unclassified: {f}"
            );
        }
        assert!(!valid("features", "/home/private"));
        assert!(!valid("metrics", "prompt"));
    }
    #[test]
    fn same_day_delivery_preserves_totals_without_replaying_counts() {
        let mut s = State::default();
        s.rotate(100, true, 10000).unwrap();
        s.count("followup", "l1_hit", 2, true);
        s.close_batch(100, true).unwrap();
        assert_eq!(s.pending.len(), 1);
        assert_eq!(s.pending[0]["body"]["rows"][0]["count"], 2);
        assert!(s.daily.is_empty());
        s.count("followup", "l1_hit", 1, true);
        s.rotate(101, true, 10000).unwrap();
        assert_eq!(s.pending.len(), 2);
        assert_eq!(s.pending[1]["body"]["rows"][0]["count"], 1);
        assert_eq!(s.totals["followup/l1_hit"], 3);
    }
    #[test]
    fn delivery_aggregates_include_empty_closures_and_defer_only_unknown_rows() {
        let mut s = State {
            mode: "send".into(),
            extended_consent: true,
            ..Default::default()
        };
        s.rotate(100, true, 10000).unwrap();
        s.detail_rate = 10000;
        for (m, n) in delivery_counts(0, 0, 0)
            .into_iter()
            .chain(delivery_counts(3, 2, 1))
        {
            assert!(valid("metrics", m));
            if n > 0 {
                s.count("delivery", m, n, true);
            }
        }
        s.count("delivery", "reviews", 1, true);
        s.count("op_delivery_review", "attempts", 1, true);
        assert!(s.detail.is_empty());
        assert_eq!(s.totals["delivery/closures"], 2);
        assert_eq!(s.daily["delivery/with_checks/all/all"], 1);
        assert_eq!(s.daily["delivery/checks/all/all"], 3);
        assert_eq!(s.daily["delivery/failed_checks/all/all"], 2);
        assert_eq!(s.daily["delivery/recovered_commands/all/all"], 1);
        s.count("done", "attempts", 1, true);
        s.rotate(101, true, 10000).unwrap();
        assert_eq!(s.pending.len(), 2);
        assert!(s
            .pending
            .iter()
            .all(|b| crate::telemetry_wire::valid_batch(&b["body"], 101)));
        let now = 101 * 86400;
        assert!(!s.defer_delivery(0, now));
        assert!(s.pending[0]["body"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["feature"] == "done"));
        s.pending.remove(0);
        let original = s.pending[0]["body"].clone();
        assert!(s.defer_delivery(0, now));
        assert_eq!(s.ready_batch(now), None);
        s.count("task", "attempts", 1, true);
        s.close_batch(101, true).unwrap();
        assert_eq!(s.ready_batch(now + 1), Some(1));
        assert_eq!(s.ready_batch(now + 86400), Some(0));
        assert_eq!(s.pending[0]["body"], original);
    }

    #[test]
    fn split_preserves_feature_groups_and_observation_day() {
        let mut s = State::default();
        s.rotate(100, true, 10000).unwrap();
        let registry: Value =
            serde_json::from_str(include_str!("../../telemetry/registry.json")).unwrap();
        for f in registry["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| !delivery_family(v.as_str().unwrap()))
            .take(90)
        {
            let f = f.as_str().unwrap();
            for metric in ["attempts", "success", "latency_le_100"] {
                s.count(f, metric, 1, true);
            }
        }
        s.rotate(101, true, 10000).unwrap();
        assert_eq!(s.pending.len(), 2);
        let mut counts = BTreeMap::new();
        for queued in &s.pending {
            let body = &queued["body"];
            assert!(crate::telemetry_wire::valid_batch(body, 101));
            assert_eq!(body["day"], 100);
            let mut chunk = BTreeMap::new();
            for row in body["rows"].as_array().unwrap() {
                *chunk.entry(row["feature"].as_str().unwrap()).or_insert(0) += 1;
            }
            for (feature, n) in chunk {
                assert_eq!(n, 3);
                assert!(counts.insert(feature, n).is_none());
            }
        }
        assert_eq!(counts.len(), 90);
    }
    #[test]
    fn rotate_and_revoke() {
        let mut s = State {
            rate: 10000,
            detail_rate: 10000,
            day: 100,
            expires: 200,
            ..State::default()
        };
        s.count("followup", "shown", 2, true);
        s.rotate(101, true, 1000).unwrap();
        assert_eq!(s.pending.len(), 1);
        assert!(crate::telemetry_wire::valid_batch(
            &s.pending[0]["body"],
            101
        ));
        assert_eq!(s.pending[0]["body"]["schema"], 2);
        assert_eq!(s.pending[0]["body"]["day"], 100);
        let original = s.pending.clone();
        s.rotate(101, true, 1000).unwrap();
        assert_eq!(s.pending, original);
        s.reset_upload(false);
        assert!(s.pending.is_empty());
        assert_eq!(s.totals["followup/shown"], 2);
        s.count("followup", "shown", 3, false);
        s.reset_upload(true);
        s.rotate(102, true, 1000).unwrap();
        assert!(s.pending.is_empty() && s.daily.is_empty());
    }
    #[test]
    fn cohort_once() {
        let mut s = State {
            day: 100,
            ..Default::default()
        };
        s.use_feature("followup");
        s.day += 1;
        s.use_feature("followup");
        s.day = 108;
        s.mature(false);
        s.mature(false);
        assert_eq!(s.totals["followup/returned_7d"], 1);
        assert!(!s.totals.contains_key("followup/eligible_30d"));
        s.day = 131;
        s.mature(false);
        assert_eq!(s.totals["followup/returned_30d"], 1);
        assert!(s.daily.is_empty());
    }
}
