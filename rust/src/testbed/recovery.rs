//! Opt-in v1 actions use a stable client operation ID even if no reply arrives.
//! Never retry act. Read the provider first, including after a lost compensation reply.
use super::{
    ledger::Ledger,
    protocol::{Effect, Op, Request},
    provider::{self, Manifest},
};
use crate::{
    bail,
    util::{self, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intent {
    pub provider: String,
    pub id: String,
    instance: String,
    fingerprint: String,
    binding: String,
}

fn binding(m: &Manifest) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{:?}", (m.path.clone(), &m.command, &m.scenario)).as_bytes())
    )
}

impl Intent {
    fn request(&self, task: &str, key: &str) -> Request {
        Request {
            task: task.into(),
            instance: self.instance.clone(),
            token: self.id.clone(),
            keys: if key.is_empty() {
                vec![]
            } else {
                vec![key.into()]
            },
            params: json!({"recovery":self.fingerprint,"operation":self.id}),
            ..Default::default()
        }
    }
    fn check(&self, m: &Manifest, task: &str, recovering: bool) -> Result<()> {
        if !m.recovery || self.binding != binding(m) || self.provider != m.name {
            bail!("recovery provider changed")
        }
        let key = "observe.recovery";
        let mut request = self.request(task, key);
        if !recovering {
            request.token.clear();
        }
        let response = provider::call(m, Op::Identify, request)?;
        if !response.ok || response.facts.get(key).map(|f| &f.value) != Some(&self.fingerprint) {
            bail!("recovery capability missing or target changed")
        }
        Ok(())
    }
    fn status(&self, m: &Manifest, task: &str) -> Result<String> {
        let key = "observe.status";
        let response = provider::call(m, Op::Observe, self.request(task, key))?;
        if response.ok {
            if let Some(f) = response.facts.get(key) {
                if f.value == "active" || (f.value == "cleared" && response.satisfied == Some(true))
                {
                    return Ok(f.value.clone());
                }
            }
        }
        bail!(
            "{} remains unresolved; check with the provider before any new action",
            self.id
        )
    }
}

fn field<'a>(params: &'a Value, key: &str) -> Result<&'a str> {
    match params.get(key).and_then(Value::as_str) {
        Some(s) if !s.trim().is_empty() && s.len() <= 128 && !s.contains(char::is_control) => Ok(s),
        _ => bail!("recoverable act needs {key}"),
    }
}

pub fn begin(
    dir: &Path,
    m: &Manifest,
    task: &str,
    instance: &str,
    params: &Value,
    ledger: &mut Ledger,
) -> Result<Effect> {
    let _guard = util::locked(&dir.join("recover-action"), util::LOCK_TIMEOUT)?;
    *ledger = Ledger::load(dir)?;
    let id = field(params, "operation")?;
    if ![Op::Identify, Op::Act, Op::Observe, Op::Compensate]
        .iter()
        .all(|op| m.supports(*op))
    {
        bail!("incomplete recovery protocol")
    }
    if ledger.effects.iter().any(|e| {
        e.provider == m.name
            && (e.effect.id == id || (e.effect.kind == "real" && e.compensated.is_empty()))
    }) {
        bail!("duplicate or unresolved action on {}", m.name)
    }
    let intent = Intent {
        provider: m.name.clone(),
        id: id.into(),
        instance: instance.into(),
        fingerprint: field(params, "recovery")?.into(),
        binding: binding(m),
    };
    intent.check(m, task, false)?;
    let effect = Effect {
        id: id.into(),
        what: format!("recoverable operation {id}"),
        kind: "real".into(),
    };
    ledger.add_effect(&m.name, instance, effect.clone(), &util::iso(util::now()));
    ledger.recovery.push(intent);
    ledger.save(dir)?;
    std::fs::File::open(dir.join(super::ledger::FILE))?.sync_all()?;
    std::fs::File::open(dir)?.sync_all()?;
    let response = provider::call(
        m,
        Op::Act,
        Request {
            id: id.into(),
            task: task.into(),
            instance: instance.into(),
            params: params.clone(),
            ..Default::default()
        },
    )?;
    if response.effects.iter().any(|e| e.id != id) {
        for extra in response.effects {
            ledger.add_effect(&m.name, instance, extra, &util::iso(util::now()));
        }
        ledger.save(dir)?;
        bail!("unexpected effects for {id}; inspect the ledger")
    }
    if !response.ok {
        bail!("operation {id} unresolved; observe before continuing")
    }
    if response.effects.len() != 1 || response.effects[0].kind != "real" {
        bail!("operation {id} unresolved: expected one real effect with the operation id")
    }
    Ok(effect)
}

pub fn recover(
    dir: &Path,
    m: &Manifest,
    task: &str,
    id: &str,
    ledger: &mut Ledger,
    authorize: impl FnOnce() -> Result<bool>,
) -> Result<()> {
    let _guard = util::locked(&dir.join("recover-action"), util::LOCK_TIMEOUT)?;
    *ledger = Ledger::load(dir)?;
    let Some(intent) = ledger
        .recovery
        .iter()
        .find(|r| r.provider == m.name && r.id == id)
    else {
        bail!("no matching recovery record")
    };
    if !ledger
        .open_effects()
        .iter()
        .any(|e| e.provider == m.name && e.effect.id == id)
    {
        return Ok(());
    }
    intent.check(m, task, true)?;
    if intent.status(m, task)? == "active" {
        if !authorize()? {
            bail!("compensation requires authorization")
        }
        let response = provider::call(m, Op::Compensate, intent.request(task, ""))?;
        if !response.ok || intent.status(m, task)? != "cleared" {
            bail!("compensation not confirmed for {id}")
        }
    }
    ledger.compensate(
        &m.name,
        id,
        &format!("verified cleared at {}", util::iso(util::now())),
    );
    ledger.save(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::fs;

    fn fixture(dir: &Path) -> Manifest {
        let script = dir.join("bridge");
        fs::write(
            &script,
            r#"cd "$(dirname "$0")" || exit 1
read -r line
case "$line" in
 *'"op":"identify"'*) echo '{"ok":true,"facts":{"observe.recovery":{"value":"target"}}}' ;;
 *'"op":"act"'*) grep -q 'op-1' testbed.json || exit 2
 echo act >>calls; echo active >status; exit 1 ;;
 *'"op":"observe"'*) state=$(cat status)
 echo '{"ok":true,"satisfied":true,"facts":{"observe.status":{"value":"'"$state"'"}}}' ;;
 *'"op":"compensate"'*) echo undo >>calls; echo cleared >status; exit 1 ;;
esac
"#,
        )
        .unwrap();
        Manifest {
            name: "fixture".into(),
            path: dir.join("fixture.toml"),
            recovery: true,
            command: format!("/bin/sh {}", script.display()),
            timeout_s: 5,
            ops: vec![Op::Identify, Op::Observe, Op::Act, Op::Compensate],
            ..Default::default()
        }
    }

    #[test]
    fn dropped_replies_survive_restart_and_stale_writers() {
        let home = Home::new("recover");
        let d = home.dir.path();
        let m = fixture(d);
        let mut l = Ledger::default();
        let p = json!({"operation":"op-1","recovery":"target"});
        assert!(begin(d, &m, "task", "", &p, &mut l).is_err());
        let stale = l.clone();
        Ledger::default().save(d).unwrap();
        assert_eq!(Ledger::load(d).unwrap().holds_task().len(), 1);
        assert!(begin(d, &m, "task", "", &p, &mut l).is_err());
        assert!(recover(d, &m, "task", "op-1", &mut l, || Ok(false)).is_err());
        assert!(recover(d, &m, "task", "op-1", &mut l, || Ok(true)).is_err());
        assert_eq!(l.open_effects().len(), 1);
        recover(d, &m, "task", "op-1", &mut l, || panic!("already cleared")).unwrap();
        stale.save(d).unwrap();
        assert!(Ledger::load(d).unwrap().holds_task().is_empty());
        assert!(begin(d, &m, "task", "", &p, &mut l).is_err());
        assert_eq!(fs::read_to_string(d.join("calls")).unwrap(), "act\nundo\n");
    }

    #[test]
    fn refuse_unknown_capability_drift_and_ambiguous_status() {
        let home = Home::new("refuse");
        let d = home.dir.path();
        let mut m = fixture(d);
        let mut l = Ledger::default();
        for p in [json!({}), json!({"operation":"op-1","recovery":"wrong"})] {
            assert!(begin(d, &m, "task", "", &p, &mut l).is_err());
        }
        assert!(!d.join("calls").exists());
        let p = json!({"operation":"op-1","recovery":"target"});
        assert!(begin(d, &m, "task", "", &p, &mut l).is_err());
        for state in ["unknown", "conflict"] {
            fs::write(d.join("status"), state).unwrap();
            assert!(recover(d, &m, "task", "op-1", &mut l, || panic!()).is_err());
        }
        m.command.push_str(" changed");
        assert!(recover(d, &m, "task", "op-1", &mut l, || panic!()).is_err());
        assert_eq!(fs::read_to_string(d.join("calls")).unwrap(), "act\n");
    }
}
