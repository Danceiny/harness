//! Conditional identification. Only an explicitly enabled provider may attest
//! that every requested fact is still readable and has the same revision.
use super::{
    broker,
    protocol::{Op, Response},
    provider::Manifest,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn scope(manifest: &Manifest, line: &Value) -> Option<String> {
    if std::env::var("HARNESS_TESTBED_VERIFY_PROVIDER").ok()? != manifest.name {
        return None;
    }
    let scope = std::env::var("HARNESS_TESTBED_SCOPE").ok()?;
    if scope.trim().is_empty()
        || line["actor"].as_str()?.is_empty()
        || line["keys"].as_array()?.is_empty()
        || line.get("token").is_some()
    {
        return None;
    }
    let mut request = line.clone();
    request.as_object_mut()?.remove("id");
    let cwd = std::env::current_dir().ok()?.canonicalize().ok()?;
    let path = manifest.path.canonicalize().ok()?;
    let material = json!([
        scope,
        cwd.to_str()?,
        path.to_str()?,
        manifest.checkout.to_str()?,
        manifest,
        request
    ]);
    Some(format!("{:x}", Sha256::digest(material.to_string())))
}

fn eligible(line: &Value, r: &Response) -> bool {
    let Some(keys) = line["keys"].as_array() else {
        return false;
    };
    r.ok && !keys.is_empty()
        && r.violations(Op::Identify).is_empty()
        && r.claim.is_none()
        && r.effects.is_empty()
        && r.error.is_none()
        && r.needs_human.is_none()
        && r.instances.is_empty()
        && r.code.is_none()
        && r.satisfied.is_none()
        && keys.len() == r.facts.len()
        && r.facts.values().all(|f| !f.version.trim().is_empty())
        && r.facts.keys().all(|key| keys.iter().any(|k| k == key))
}

pub(super) fn remember(key: &str, line: &Value, response: &Response) {
    if eligible(line, response) {
        if let Ok(text) = serde_json::to_string(response) {
            broker::put(key, &text)
        }
    }
}

pub(super) fn lookup(
    key: &str,
    line: &Value,
    check: impl FnOnce(&Value) -> Option<Value>,
) -> Option<Response> {
    validated(&broker::get(key)?, line, check)
}

fn validated(
    text: &str,
    line: &Value,
    check: impl FnOnce(&Value) -> Option<Value>,
) -> Option<Response> {
    let cached: Response = serde_json::from_str(text).ok()?;
    if !eligible(line, &cached) {
        return None;
    }
    let versions: BTreeMap<_, _> = cached.facts.iter().map(|(k, f)| (k, &f.version)).collect();
    let mut probe = line.clone();
    probe["verify_versions"] = json!(versions);
    probe["id"] = json!(crate::util::random_hex(8).ok()?);
    let answer = check(&probe)?;
    (answer == json!({"ok":true,"verified":versions})).then_some(cached)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_current_authority_can_reuse() {
        let line = json!({"keys":["code.a","route.b"]});
        let text=json!({"ok":true,"facts":{"code.a":{"value":"a","version":"1"},"route.b":{"value":"b","version":"2"}}}).to_string();
        assert!(validated(&text, &line, |p| Some(
            json!({"ok":true,"verified":p["verify_versions"]})
        ))
        .is_some());
        for reply in [
            None,
            Some(json!({"ok":true})),
            Some(json!({"ok":true,"verified":{"code.a":"1"}})),
            Some(json!({"ok":true,"verified":{"code.a":"1","route.b":"3"}})),
        ] {
            assert!(validated(&text, &line, |_| reply).is_none());
        }
        assert!(validated(&text, &json!({"keys":["code.a"]}), |_| panic!()).is_none());
    }
}
