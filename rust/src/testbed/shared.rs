//! Sole execution boundary for opt-in stateless identify calls. The helper
//! receives data only, never executable paths, envs or a client-selected URL.
use super::{
    pool,
    protocol::{Op, Request, VERSION},
    provider::Manifest,
    scheduler,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    project: String,
    scope: String,
    request: Request,
}

fn hash(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}

fn endpoint(home: &Path, name: &str) -> io::Result<PathBuf> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let root = home.join("providers");
    let path = root.join(format!("{name}.sock"));
    let dir = fs::symlink_metadata(&root)?;
    let socket = fs::symlink_metadata(&path)?;
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    if !dir.is_dir()
        || dir.uid() != uid
        || dir.mode() & 0o077 != 0
        || !socket.file_type().is_socket()
        || socket.uid() != uid
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(path)
}

fn valid(request: &Request) -> bool {
    request.op == Some(Op::Identify)
        && request.v == VERSION
        && !request.actor.is_empty()
        && !request.id.is_empty()
        && request.token.is_empty()
        && request.if_version.is_empty()
        && (1..=300).contains(&request.deadline_s)
}

// Only unavailable *before* handoff means use the original local command.
// Once submitted, never bypass the queue, retry failures or hide a refusal.
pub(super) fn try_read(m: &Manifest, r: &Request) -> io::Result<Option<Value>> {
    if std::env::var("HARNESS_TESTBED_POOL_PROVIDER")
        .ok()
        .as_deref()
        != Some(m.name.as_str())
        || !valid(r)
    {
        return Ok(None);
    }
    let Ok(scope) = std::env::var("HARNESS_TESTBED_SCOPE") else {
        return Ok(None);
    };
    if scope.trim().is_empty() {
        return Ok(None);
    }
    let dir = super::broker::directory()?;
    match endpoint(&dir, &m.name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let cwd = std::env::current_dir()?.canonicalize()?;
    let manifest = m.path.canonicalize()?;
    let checkout = if m.checkout.as_os_str().is_empty() {
        cwd.clone()
    } else {
        m.checkout.canonicalize()?
    };
    let project = hash(&json!(checkout));
    let scope = hash(&json!([
        project, cwd, manifest, scope, m, r.actor, r.task, r.instance
    ]));
    let data = serde_json::to_string(&Envelope {
        project,
        scope,
        request: r.clone(),
    })?;
    let reply = super::broker::request(&dir, &data, Duration::from_secs(r.deadline_s))?;
    let value: Value = serde_json::from_str(&reply)?;
    if !value["ok"].is_boolean() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(value))
}

pub(super) fn execute(data: &str) -> io::Result<String> {
    let Envelope {
        project,
        scope,
        request,
    } = serde_json::from_str(data)?;
    if !valid(&request)
        || [&project, &scope]
            .iter()
            .any(|s| s.len() != 64 || !s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = endpoint(&super::broker::directory()?, &request.provider)?;
    let meta = fs::symlink_metadata(&path)?;
    let mut semantics = serde_json::to_value(&request)?;
    semantics
        .as_object_mut()
        .ok_or(io::ErrorKind::InvalidInput)?
        .remove("id");
    let key = hash(&json!([project, scope, meta.dev(), meta.ino(), semantics]));
    let timeout = Duration::from_secs(request.deadline_s);
    let start = Instant::now();
    scheduler::run(&project, &key, timeout, || {
        let remaining = timeout
            .checked_sub(start.elapsed())
            .ok_or(io::ErrorKind::TimedOut)?;
        pool::exchange(&path, &scope, &serde_json::to_string(&request)?, remaining)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_forward_mutations_or_unknown_versions() {
        let mut request = Request {
            op: Some(Op::Identify),
            actor: "engineer".into(),
            id: "id".into(),
            v: VERSION,
            deadline_s: 5,
            ..Default::default()
        };
        assert!(valid(&request));
        for op in Op::ALL {
            request.op = Some(op);
            assert_eq!(valid(&request), op == Op::Identify);
        }
        request.op = Some(Op::Identify);
        request.token = "claim".into();
        assert!(!valid(&request));
        request.token.clear();
        request.v += 1;
        assert!(!valid(&request));
        assert!(endpoint(Path::new("/"), "../outside").is_err());
    }
}
