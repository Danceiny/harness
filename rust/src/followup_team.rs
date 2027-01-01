//! Optional one-request team service. A trusted transport must fix the project
//! directory and HARNESS_TEAM_PRINCIPAL for each authenticated caller. Expose
//! only this handler, never the general CLI. Clients send references, not text.
//!
//! An operator maintains team-policy.json in the service's private directory.
//! Each entry is an independently verified, shareable summary. Missing entries
//! are private. Replace the policy atomically on source ACL changes, and renew
//! expires_at (Unix seconds) only after checking the upstream permissions.

use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const DENIED: &str = "team fact unavailable";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    project: String,
    expires_at: i64,
    members: Vec<String>,
    #[serde(default)]
    reviewers: Vec<String>,
    sources: BTreeMap<String, Source>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    revision: String,
    summary: String,
    evidence: String,
    observed_at: i64,
    // An empty set grants nobody access. Project-wide access must be explicit.
    readers: Audience,
    promotion: Promotion,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Audience {
    Project(Project),
    Members(Vec<String>),
}

#[derive(Deserialize, Serialize)]
enum Project {
    #[serde(rename = "project")]
    All,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Promotion {
    VerifiedLowRisk,
    Review,
}

#[derive(Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
enum Request {
    #[serde(rename = "team.list")]
    List { project: String },
    #[serde(rename = "team.submit")]
    Submit {
        project: String,
        source: String,
        revision: String,
    },
    #[serde(rename = "team.get")]
    Get {
        project: String,
        source: String,
        revision: String,
    },
    #[serde(rename = "team.review")]
    Review {
        project: String,
        source: String,
        revision: String,
        approve: bool,
        candidate: String,
    },
}

#[derive(Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    Approved,
    Rejected,
}

#[derive(Deserialize, Serialize)]
struct Decision {
    status: Status,
    submitter: String,
    reviewer: Option<String>,
    updated_at: i64,
}

impl Source {
    fn visible(&self, user: &str) -> bool {
        match &self.readers {
            Audience::Project(_) => true,
            Audience::Members(names) => names.iter().any(|name| name == user),
        }
    }

    // Bind the decision to the full content and audience. A changed ACL,
    // summary or promotion rule cannot silently inherit a previous review.
    fn key(&self, project: &str, source: &str) -> Result<String, String> {
        let bytes = serde_json::to_vec(&(project, source, self)).map_err(|_| DENIED)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn view(&self, source: &str, status: Status) -> Value {
        json!({"source":source, "revision":self.revision, "summary":self.summary,
               "evidence":self.evidence,"observed_at":self.observed_at,"status":status})
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Client {
    transport: PathBuf,
    project: String,
}

// One bounded exchange, without a shell. The trusted executable owns the
// destination and identity. No stale local fallback, including on a timeout.
fn exchange(dir: &Path, program: &Path, data: Vec<u8>, timeout: Duration) -> Result<Value, String> {
    const MAX_REPLY: u64 = 1024 * 1024;
    let mut child = Command::new(program)
        .current_dir(dir)
        .env_remove("HARNESS_TEAM_PRINCIPAL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| DENIED)?;
    let mut input = child.stdin.take().ok_or(DENIED)?;
    let output = child.stdout.take().ok_or(DENIED)?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let _ = util::feed(&mut input, &data);
    });
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if output.take(MAX_REPLY + 1).read_to_end(&mut bytes).is_ok()
            && bytes.len() as u64 <= MAX_REPLY
        {
            let _ = tx.send(bytes);
        }
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let bytes = rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .map_err(|_| DENIED)?;
                let value: Value = serde_json::from_slice(&bytes).map_err(|_| DENIED)?;
                return value
                    .is_object()
                    .then_some(value)
                    .ok_or_else(|| DENIED.into());
            }
            Ok(Some(_)) => return Err(DENIED.into()),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("team transport incomplete; retry the same reference".into());
            }
        }
    }
}

fn client(dir: &Path, req: &Value) -> Result<Value, String> {
    let config = dir.join("team-client.json");
    let file = config.symlink_metadata().map_err(|_| DENIED)?;
    if !file.is_file() || file.mode() & 0o077 != 0 {
        return Err("team-client.json must be private".into());
    }
    let client: Client = serde_json::from_value(
        util::read_json(&config)
            .map_err(|_| DENIED)?
            .ok_or(DENIED)?,
    )
    .map_err(|_| DENIED)?;
    let request = &req["request"];
    // Validate the exact body before it crosses the machine boundary. In
    // particular, arbitrary evidence and identity fields must never be sent.
    let _: Request = serde_json::from_value(request.clone()).map_err(|_| "invalid team request")?;
    let payload = util::json_line(request).map_err(|_| DENIED)?;
    if req.as_object().map(|obj| obj.len()) != Some(2)
        || payload.len() > 8192
        || !client.transport.is_absolute()
        || request["project"] != client.project
        || client.project.trim().is_empty()
    {
        return Err(DENIED.into());
    }
    exchange(
        dir,
        &client.transport,
        payload.into_bytes(),
        // Publishing and review run outside the interactive lookup budget.
        util::patience(Duration::from_secs(match request["op"].as_str() {
            Some("team.submit" | "team.review") => 10,
            _ => 2,
        })),
    )
}

pub fn handle(dir: &Path, req: &Value) -> Result<Value, String> {
    if req["op"] == "team.client" {
        return client(dir, req);
    }
    let user = std::env::var("HARNESS_TEAM_PRINCIPAL").map_err(|_| DENIED)?;
    let request: Request =
        serde_json::from_value(req.clone()).map_err(|_| "invalid team request")?;
    let path = dir.join("team-decisions.json");
    let _lock = util::locked(&path, Duration::from_millis(150)).map_err(|_| "team busy")?;
    let config = util::read_json(&dir.join("team-policy.json"))
        .map_err(|_| DENIED)?
        .ok_or(DENIED)?;
    let policy: Policy = serde_json::from_value(config).map_err(|_| DENIED)?;
    let now = chrono::Utc::now().timestamp();
    if user.trim().is_empty()
        || !policy.members.contains(&user)
        || policy.project.trim().is_empty()
        || policy.expires_at <= now
    {
        return Err(DENIED.into());
    }
    let reviewer = policy.reviewers.contains(&user);
    let mut decisions: BTreeMap<String, Decision> =
        serde_json::from_value(util::read_json_or(&path, json!({})).map_err(|_| DENIED)?)
            .map_err(|_| DENIED)?;
    let (project, source, revision) = match &request {
        Request::List { project } => {
            if project != &policy.project {
                return Err(DENIED.into());
            }
            let mut items = Vec::new();
            for (id, fact) in &policy.sources {
                if !fact.visible(&user) {
                    continue;
                }
                let key = fact.key(project, id)?;
                if let Some(d) = decisions.get(&key) {
                    if d.status == Status::Approved || d.submitter == user || reviewer {
                        let mut item = fact.view(id, d.status);
                        if reviewer && d.status == Status::Pending {
                            item["candidate"] = json!(key);
                        }
                        items.push(item);
                    }
                }
            }
            return Ok(json!({"items":items}));
        }
        Request::Get {
            project,
            source,
            revision,
        }
        | Request::Review {
            project,
            source,
            revision,
            ..
        }
        | Request::Submit {
            project,
            source,
            revision,
        } => (project, source, revision),
    };
    let fact = policy.sources.get(source).ok_or(DENIED)?;
    if project != &policy.project
        || !fact.visible(&user)
        || revision != &fact.revision
        || revision.trim().is_empty()
        || fact.evidence.trim().is_empty()
        || fact.summary.trim().is_empty()
        || fact.observed_at <= 0
        || fact.observed_at > now
    {
        return Err(DENIED.into());
    }
    let key = fact.key(project, source)?;
    let status = match request {
        Request::Get { .. } => {
            let d = decisions.get(&key).ok_or(DENIED)?;
            if d.status != Status::Approved {
                return Err(DENIED.into());
            }
            return Ok(fact.view(source, d.status));
        }
        Request::Submit { .. } => {
            if let Some(d) = decisions.get(&key) {
                if d.status != Status::Approved && d.submitter != user && !reviewer {
                    return Err(DENIED.into());
                }
                return Ok(json!({"status":d.status}));
            }
            let status = match fact.promotion {
                Promotion::VerifiedLowRisk => Status::Approved,
                Promotion::Review => Status::Pending,
            };
            decisions.insert(
                key,
                Decision {
                    status,
                    submitter: user,
                    reviewer: None,
                    updated_at: now,
                },
            );
            status
        }
        Request::Review {
            approve,
            ref candidate,
            ..
        } => {
            if candidate != &key {
                return Err(DENIED.into());
            }
            let d = decisions.get_mut(&key).ok_or(DENIED)?;
            if !reviewer || d.submitter == user || !matches!(fact.promotion, Promotion::Review) {
                return Err(DENIED.into());
            }
            let status = if approve {
                Status::Approved
            } else {
                Status::Rejected
            };
            if d.status != Status::Pending {
                if d.reviewer.as_ref() == Some(&user) && d.status == status {
                    return Ok(json!({"status":status}));
                }
                return Err(DENIED.into());
            }
            d.status = status;
            d.reviewer = Some(user);
            d.updated_at = now;
            status
        }
        Request::List { .. } => unreachable!(),
    };
    let value = serde_json::to_value(&decisions).map_err(|_| DENIED)?;
    util::write_json(&path, &value, util::PRIVATE_MODE).map_err(|_| "team write failed")?;
    Ok(json!({"status":status}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn policy() -> Value {
        json!({"project":"p","expires_at":chrono::Utc::now().timestamp()+120,
            "members":["alice","bob","carol"],"reviewers":["alice","bob"],
            "sources":{"build":{"revision":"1","summary":"tests passed","evidence":"ci-2",
                "observed_at":100,"readers":"project","promotion":"verified_low_risk"},
            "incident":{"revision":"1","summary":"recovered","evidence":"log-1",
                "observed_at":100,"readers":["alice","bob"],"promotion":"review"}}})
    }

    fn save(dir: &Path, data: &Value) {
        util::write_json(&dir.join("team-policy.json"), data, util::PRIVATE_MODE).unwrap();
    }

    fn req(op: &str, source: &str) -> Value {
        json!({"op":op,"project":"p","source":source,"revision":"1"})
    }

    #[test]
    fn private_by_default_and_auto_publication_uses_only_authoritative_text() {
        let mut home = Home::new("followup-team");
        let dir = home.machine();
        let submit = req("team.submit", "build");
        home.set_more("HARNESS_TEAM_PRINCIPAL", "alice");
        assert!(handle(&dir, &submit).is_err());
        let mut cfg = policy();
        save(&dir, &cfg);
        for field in ["principal", "summary", "permissions", "reviewer"] {
            let mut spoof = submit.clone();
            spoof[field] = json!("bob");
            assert!(handle(&dir, &spoof).is_err());
        }
        let get = req("team.get", "build");
        assert!(handle(&dir, &get).is_err());
        for _ in 0..2 {
            assert_eq!(handle(&dir, &submit).unwrap()["status"], "approved");
        }
        home.set_more("HARNESS_TEAM_PRINCIPAL", "carol");
        assert_eq!(handle(&dir, &get).unwrap()["summary"], "tests passed");
        let mut other = get.clone();
        other["project"] = json!("elsewhere");
        assert!(handle(&dir, &other).is_err());
        cfg["expires_at"] = json!(1);
        save(&dir, &cfg);
        assert!(handle(&dir, &get).is_err());
    }

    #[test]
    fn manual_review_requires_independent_reviewer_and_current_source_access() {
        let mut home = Home::new("followup-review");
        let dir = home.machine();
        let mut cfg = policy();
        save(&dir, &cfg);
        home.set_more("HARNESS_TEAM_PRINCIPAL", "alice");
        let submit = req("team.submit", "incident");
        let get = req("team.get", "incident");
        let list = json!({"op":"team.list","project":"p"});
        let mut review = req("team.review", "incident");
        review["approve"] = json!(true);
        assert_eq!(handle(&dir, &submit).unwrap()["status"], "pending");
        review["candidate"] = handle(&dir, &list).unwrap()["items"][0]["candidate"].clone();
        assert!(handle(&dir, &review).is_err());
        home.set_more("HARNESS_TEAM_PRINCIPAL", "bob");
        assert!(handle(&dir, &get).is_err());
        assert_eq!(
            handle(&dir, &list).unwrap()["items"][0]["status"],
            "pending"
        );
        handle(&dir, &review).unwrap();
        assert!(handle(&dir, &get).is_ok());
        home.set_more("HARNESS_TEAM_PRINCIPAL", "carol");
        assert_eq!(handle(&dir, &list).unwrap()["items"], json!([]));
        assert!(handle(&dir, &get).is_err());
        home.set_more("HARNESS_TEAM_PRINCIPAL", "bob");
        cfg["sources"]["incident"]["summary"] = json!("new text under same revision");
        save(&dir, &cfg);
        assert!(handle(&dir, &get).is_err());
        home.set_more("HARNESS_TEAM_PRINCIPAL", "alice");
        handle(&dir, &submit).unwrap();
        home.set_more("HARNESS_TEAM_PRINCIPAL", "bob");
        assert!(handle(&dir, &review).is_err());
        review["candidate"] = handle(&dir, &list).unwrap()["items"][0]["candidate"].clone();
        review["approve"] = json!(false);
        assert_eq!(handle(&dir, &review).unwrap()["status"], "rejected");
        home.set_more("HARNESS_TEAM_PRINCIPAL", "alice");
        assert_eq!(handle(&dir, &submit).unwrap()["status"], "rejected");
        cfg["sources"]["incident"]["readers"] = json!(["bob"]);
        save(&dir, &cfg);
        assert!(handle(&dir, &submit).is_err());
        assert_eq!(handle(&dir, &list).unwrap()["items"], json!([]));
    }

    #[test]
    fn local_client_sends_only_references_and_never_returns_stale_content() {
        use std::os::unix::fs::PermissionsExt;
        let mut home = Home::new("followup-client");
        home.set_more("HARNESS_TEAM_PRINCIPAL", "untrusted");
        let dir = home.machine();
        let program = dir.join("transport");
        let mut call = json!({"op":"team.client","request":req("team.get","build")});
        assert!(handle(&dir, &call).is_err());
        util::write_json(
            &dir.join("team-client.json"),
            &json!({"project":"p","transport":program}),
            0o600,
        )
        .unwrap();
        let script = |body: &str| {
            std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        script(
            r#"test -z "$HARNESS_TEAM_PRINCIPAL" || exit 2
sleep 3 # longer than a lookup waits: how fast this machine starts a program is not the point
while IFS= read -r line || test -n "$line"; do
    printf '%s\n' "$line"
done >sent
echo '{"summary":"available"}'"#,
        );
        assert_eq!(handle(&dir, &call).unwrap()["summary"], "available");
        assert_eq!(
            util::read_json(&dir.join("sent")).unwrap().unwrap(),
            call["request"]
        );
        script("exit 1");
        assert!(handle(&dir, &call).is_err());
        script("echo '{}'");
        call["request"]["principal"] = json!("alice");
        assert!(handle(&dir, &call).is_err());
        call["request"] = json!({"op":"team.list","project":"elsewhere"});
        assert!(handle(&dir, &call).is_err());
        script("exec sleep 600");
        assert!(exchange(&dir, &program, vec![], Duration::from_millis(50)).is_err());
    }
}
