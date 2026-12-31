//! What a check does to its environment around its run (H8): a party of resources claimed all or
//! nothing, changes prepared, real actions taken, and every effect undone afterwards, whether the run
//! passed, failed or never started.
//!
//! Each step goes through the provider, and each claim and effect is written to the task's ledger as
//! it happens, so one that cannot be given back or undone holds the task (`testbed` in the
//! Definition of Done) until a person does it with `harness testbed unclaim` or `compensate`.
//!
//! The project item says it:
//!
//! ```toml
//! [[dod.item]]
//! id = "delivered"
//! run = "sh e2e/delivery.sh"
//! provider = "devices"
//! claim = ["phone-old", "phone-new", "tablet"]     # all three, or none
//! prepare = { "config.push" = "sandbox" }          # set before the run, put back after
//! act = { send = "hello" }                         # a real action, compensated after
//! ```

use serde_json::{json, Map, Value};

use super::ledger::{Held, Ledger};
use super::protocol::{Effect, Op, Request, Response};
use super::provider::{self, Manifest};
use crate::util::Result;

/// What an item does around its run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub discover: bool,
    /// Resources to claim together, in the order written.
    pub claim: Vec<String>,
    /// `key → value` to prepare, in the order written.
    pub prepare: Vec<(String, String)>,
    /// Parameters of one real action, taken once the environment is checked and before the run.
    pub act: Option<Value>,
}

impl Plan {
    /// The plan of a project item's `claim`, `prepare` and `act`. A wrong type is refused with the field named.
    pub fn of(item: &Map<String, Value>) -> Result<Plan> {
        let mut plan = Plan::default();
        if let Some(flag) = item.get("discover") {
            let Some(enabled) = flag.as_bool() else {
                crate::bail!("discover must be a boolean")
            };
            plan.discover = enabled;
        }
        match item.get("claim") {
            None => {}
            Some(Value::Array(names)) => {
                for name in names {
                    let Some(name) = name.as_str().filter(|name| !name.trim().is_empty()) else {
                        crate::bail!("claim: every entry is the name of a resource, found {name}");
                    };
                    if !plan.claim.iter().any(|known| known == name) {
                        plan.claim.push(name.to_string());
                    }
                }
            }
            Some(other) => crate::bail!("claim: wanted a list of resources, found {other}"),
        }
        match item.get("prepare") {
            None => {}
            Some(Value::Object(pairs)) => {
                for (key, value) in pairs {
                    let value = value
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| value.to_string());
                    plan.prepare.push((key.clone(), value));
                }
            }
            Some(other) => crate::bail!("prepare: wanted a table of key = value, found {other}"),
        }
        match item.get("act") {
            None => {}
            Some(Value::Object(params)) => plan.act = Some(Value::Object(params.clone())),
            Some(other) => crate::bail!("act: wanted a table of parameters, found {other}"),
        }
        Ok(plan)
    }

    pub fn is_empty(&self) -> bool {
        self.claim.is_empty() && self.prepare.is_empty() && self.act.is_none()
    }

    /// The operations this plan runs that need authorization: undoing is authorized with doing.
    pub fn ops(&self) -> Vec<Op> {
        let mut ops = Vec::new();
        if !self.claim.is_empty() {
            ops.push(Op::Claim);
        }
        if !self.prepare.is_empty() {
            ops.push(Op::Prepare);
        }
        if self.act.is_some() {
            ops.push(Op::Act);
        }
        if !self.prepare.is_empty() || self.act.is_some() {
            ops.push(Op::Compensate);
        }
        ops
    }

    /// One line, for the authorization request and messages.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.claim.is_empty() {
            parts.push(format!("claim {}", self.claim.join(", ")));
        }
        if !self.prepare.is_empty() {
            let pairs: Vec<String> = self
                .prepare
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            parts.push(format!("prepare {}", pairs.join(", ")));
        }
        if let Some(act) = &self.act {
            parts.push(format!("act {act}"));
        }
        parts.join("; ")
    }
}

/// Why a provider said no, in one line.
fn refusal(response: &Response) -> String {
    let code = response.code.as_deref().unwrap_or("refused");
    let error = response
        .error
        .as_deref()
        .filter(|error| !error.is_empty())
        .unwrap_or("no reason given");
    format!("{code}: {error}")
}

fn ask(manifest: &Manifest, op: Op, request: Request) -> std::result::Result<Response, String> {
    match provider::call(manifest, op, request) {
        Err(error) => Err(error.message),
        Ok(response) if !response.ok => Err(refusal(&response)),
        Ok(response) => Ok(response),
    }
}

/// Claim every resource of `resources` for `task`, or none: when one is refused, the ones already
/// claimed are given back, in reverse order, and the refusal is the error. Each claim is on `ledger`
/// once it is made; one that cannot be given back stays there, holding the task, and the error says so.
/// `keys` are the spec keys the claims satisfy.
pub fn claim_party(
    manifest: &Manifest,
    task: &str,
    instance: &str,
    resources: &[String],
    keys: &[String],
    ledger: &mut Ledger,
) -> std::result::Result<Vec<Held>, String> {
    let mut held: Vec<Held> = Vec::new();
    for resource in resources {
        let request = Request {
            task: task.to_string(),
            instance: instance.to_string(),
            params: json!({ "resource": resource }),
            ..Default::default()
        };
        let claim = match ask(manifest, Op::Claim, request) {
            Ok(response) => response
                .claim
                .ok_or_else(|| format!("{resource}: the provider said ok and gave no claim")),
            Err(why) => Err(format!("{resource}: {why}")),
        };
        match claim {
            Ok(claim) => {
                let one = Held {
                    provider: manifest.name.clone(),
                    instance: instance.to_string(),
                    claim,
                    keys: keys.to_vec(),
                };
                ledger.add_claim(one.clone());
                held.push(one);
            }
            Err(why) => {
                let mut message =
                    format!("not claimed, so none of {} is: {why}", resources.join(", "));
                let stuck = release(manifest, task, &held, ledger);
                if !stuck.is_empty() {
                    message.push_str(&format!(
                        "; and {} could not be given back",
                        stuck.join("; ")
                    ));
                }
                return Err(message);
            }
        }
    }
    Ok(held)
}

/// Give back every claim of `held`, in reverse order. A claim given back leaves `ledger`; the ones
/// that could not be are returned, each with why, and stay.
pub fn release(manifest: &Manifest, task: &str, held: &[Held], ledger: &mut Ledger) -> Vec<String> {
    let mut stuck = Vec::new();
    for one in held.iter().rev() {
        let request = Request {
            task: task.to_string(),
            instance: one.instance.clone(),
            token: one.claim.token.clone(),
            params: json!({ "resource": one.claim.resource }),
            ..Default::default()
        };
        match ask(manifest, Op::Unclaim, request) {
            Ok(_) => {
                ledger.release(&manifest.name, &one.claim.resource);
            }
            Err(why) => stuck.push(format!("{} ({why})", one.claim.resource)),
        }
    }
    stuck
}

/// Prepare each `key = value` in order. Every effect goes on `ledger` as it is reported. On a refusal,
/// what was prepared so far is undone and the refusal is the error.
pub fn prepare(
    manifest: &Manifest,
    task: &str,
    instance: &str,
    pairs: &[(String, String)],
    original: Option<&super::Fingerprint>,
    ledger: &mut Ledger,
    at: &str,
) -> std::result::Result<Vec<Effect>, String> {
    let mut made = Vec::new();
    for (key, value) in pairs {
        let prepared = (|| {
            let mut request = Request {
                task: task.to_string(),
                instance: instance.to_string(),
                params: json!({ "key": key, "value": value }),
                ..Default::default()
            };
            let Some(original) = original else {
                let response = ask(manifest, Op::Prepare, request)?;
                for effect in response.effects {
                    ledger.add_effect(&manifest.name, instance, effect.clone(), at);
                    made.push(effect);
                }
                return Ok(());
            };
            let fact = original
                .get(key)
                .ok_or_else(|| format!("missing original value for {key}"))?;
            request.if_version.insert(key.clone(), fact.version.clone());
            request.id = crate::util::random_hex(8).map_err(|e| e.to_string())?;
            let dir = crate::tasks::task_dir(task);
            // Persist the baseline before giving the provider a chance to write.
            // A crash, timeout or malformed response must not make the new
            // value look like a clean environment to the next run.
            let index = ledger.effects.len();
            ledger.effects.push(super::ledger::Open {
                preparation: Some(request.id.clone()),
                restore: Some((key.clone(), crate::util::digest(&fact.value, 64))),
                provider: manifest.name.clone(),
                instance: instance.into(),
                effect: Effect {
                    what: format!("verify original {key} on {instance} before retrying"),
                    kind: "unconfirmed prepare".into(),
                    id: String::new(),
                },
                at: at.into(),
                ..Default::default()
            });
            ledger.save(&dir).map_err(|e| e.to_string())?;
            let response = ask(manifest, Op::Prepare, request)?;
            let [effect] = response.effects.as_slice() else {
                return Err(format!("unverified write on {instance}: expected one undo token; inspect {key} before retrying"));
            };
            if response.needs_human.is_some()
                || effect.id.trim().is_empty()
                || effect.kind != "undo"
                || (!response.instances.is_empty() && response.instances != [instance])
                // Recovery references remain reserved after their effects clear.
                || ledger.recovery.iter().any(|r| r.provider == manifest.name && r.id == effect.id)
                || ledger
                    .open_effects()
                    .iter()
                    .any(|o| o.provider == manifest.name && o.effect.id == effect.id)
            {
                return Err(format!("untrusted undo token on {instance}: inspect {key}"));
            }
            ledger.effects[index].effect = effect.clone();
            made.push(effect.clone());
            ledger.save(&dir).map_err(|e| e.to_string())
        })();
        match prepared {
            Ok(()) => {}
            Err(why) => {
                let mut message = format!("{key} not prepared: {why}");
                let stuck = compensate(manifest, task, &made, ledger);
                if !stuck.is_empty() {
                    message.push_str(&format!("; and {} could not be undone", stuck.join("; ")));
                }
                return Err(message);
            }
        }
    }
    Ok(made)
}

/// Take one real action. Its effects go on `ledger`.
pub fn act(
    manifest: &Manifest,
    task: &str,
    instance: &str,
    params: &Value,
    ledger: &mut Ledger,
    at: &str,
) -> std::result::Result<Vec<Effect>, String> {
    if manifest.recovery {
        return super::recovery::begin(
            &crate::tasks::task_dir(task),
            manifest,
            task,
            instance,
            params,
            ledger,
        )
        .map(|effect| vec![effect])
        .map_err(|e| e.to_string());
    }
    if params.get("recovery").is_some() {
        return Err("provider does not declare recovery".into());
    }
    let request = Request {
        task: task.to_string(),
        instance: instance.to_string(),
        params: params.clone(),
        ..Default::default()
    };
    let response = ask(manifest, Op::Act, request).map_err(|why| format!("not acted: {why}"))?;
    for effect in &response.effects {
        ledger.add_effect(&manifest.name, instance, effect.clone(), at);
    }
    Ok(response.effects)
}

/// Undo every effect of `effects`, newest first. One undone is marked compensated on `ledger`; the
/// ones that could not be are returned, each with why, and stay open.
pub fn compensate(
    manifest: &Manifest,
    task: &str,
    effects: &[Effect],
    ledger: &mut Ledger,
) -> Vec<String> {
    let mut stuck = Vec::new();
    for effect in effects.iter().rev() {
        if ledger
            .recovery
            .iter()
            .any(|r| r.provider == manifest.name && r.id == effect.id)
        {
            // The stage has already gated its declared operations, including compensation.
            if let Err(error) = super::recovery::recover(
                &crate::tasks::task_dir(task),
                manifest,
                task,
                &effect.id,
                ledger,
                || Ok(true),
            ) {
                stuck.push(format!("{} ({error})", effect.what));
            }
            continue;
        }
        let request = Request {
            task: task.to_string(),
            instance: ledger
                .open_effects()
                .into_iter()
                .find(|o| o.provider == manifest.name && o.effect.id == effect.id)
                .map(|o| o.instance.clone())
                .unwrap_or_default(),
            token: effect.id.clone(),
            ..Default::default()
        };
        match ask(manifest, Op::Compensate, request)
            .and_then(|_| verify_restore(manifest, task, ledger, &effect.id))
        {
            Ok(_) => {
                ledger.compensate(
                    &manifest.name,
                    &effect.id,
                    &format!(
                        "compensated by the item at {}",
                        crate::util::iso(crate::util::now())
                    ),
                );
            }
            Err(why) => stuck.push(format!(
                "{} ({why}): `harness testbed compensate {} {}`",
                effect.what, manifest.name, effect.id
            )),
        }
    }
    stuck
}

pub fn verify_restore(
    manifest: &Manifest,
    task: &str,
    ledger: &Ledger,
    id: &str,
) -> std::result::Result<(), String> {
    let Some(open) = ledger
        .open_effects()
        .into_iter()
        .find(|o| o.provider == manifest.name && o.effect.id == id)
    else {
        return Err("no open effect".into());
    };
    check_original(manifest, task, open)
}

fn check_original(
    manifest: &Manifest,
    task: &str,
    open: &super::ledger::Open,
) -> std::result::Result<(), String> {
    if let Some((key, expected)) = &open.restore {
        let answer = ask(
            manifest,
            Op::Identify,
            Request {
                task: task.into(),
                instance: open.instance.clone(),
                keys: vec![key.clone()],
                ..Default::default()
            },
        )?;
        if answer.instances != [open.instance.as_str()]
            || answer.needs_human.is_some()
            || !answer.facts.get(key).is_some_and(|f| {
                (f.provider.is_empty() || f.provider == manifest.name)
                    && crate::util::digest(&f.value, 64) == *expected
            })
        {
            return Err(format!("{}: {key} restoration unverified", open.instance));
        }
    }
    Ok(())
}

/// Called under the task's recovery-stage lock. Never compensate a prepare
/// request ID: only a real undo token can authorize provider-side cleanup.
pub fn reconcile_preparations(
    root: &std::path::Path,
    task: &str,
    ledger: &mut Ledger,
) -> crate::util::Result<()> {
    let mut changed = false;
    for pending in ledger.effects.iter_mut().filter(|e| e.awaiting_receipt()) {
        let provider = super::run::find_provider(root, &pending.provider)?;
        if pending.restore.is_none() || pending.instance.is_empty() {
            crate::bail!("{}: incomplete preparation record", pending.provider);
        }
        check_original(&provider, task, pending).map_err(|why| {
            crate::util::HarnessError::new(format!(
                "{}: {why}; missing undo receipt, restore the original value and retry",
                pending.provider
            ))
        })?;
        pending.compensated = format!(
            "original value observed at {}",
            crate::util::iso(crate::util::now())
        );
        changed = true;
    }
    if changed {
        ledger.save(&crate::tasks::task_dir(task))?;
    }
    Ok(())
}

pub fn checked_ledger(root: &std::path::Path, task: &str) -> crate::util::Result<Ledger> {
    let dir = crate::tasks::task_dir(task);
    let _guard = crate::util::locked(&dir.join("recovery-stage"), crate::util::LOCK_TIMEOUT)?;
    let mut ledger = Ledger::load(&dir)?;
    reconcile_preparations(root, task, &mut ledger)?;
    Ok(ledger)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fake(dir: &Path) -> Manifest {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testbed");
        for name in ["fake.toml", "fake-provider.sh"] {
            std::fs::copy(fixtures.join(name), dir.join(name)).expect("copy the fake");
        }
        Manifest::load(&dir.join("fake.toml")).expect("the fake loads")
    }

    // The provider calls sed, cat and other tools through PATH. Hold the
    // environment lock for every call, including rollback after a refusal.
    fn scratch() -> crate::testutil::Home {
        crate::testutil::Home::new("testbed-stage-")
    }

    #[test]
    fn a_plan_is_read_from_the_item_and_a_wrong_type_is_named() {
        let item: Map<String, Value> = serde_json::from_value(json!({
            "claim": ["a", "b", "a"], "prepare": {"route.lane": "lane-x"}, "act": {"order": "1"}
        }))
        .unwrap();
        let plan = Plan::of(&item).unwrap();
        assert_eq!(plan.claim, ["a", "b"]);
        assert_eq!(
            plan.prepare,
            [("route.lane".to_string(), "lane-x".to_string())]
        );
        assert_eq!(
            plan.ops(),
            [Op::Claim, Op::Prepare, Op::Act, Op::Compensate]
        );
        let bad: Map<String, Value> = serde_json::from_value(json!({"claim": "a"})).unwrap();
        assert!(Plan::of(&bad).unwrap_err().message.starts_with("claim:"));
        assert!(Plan::of(&Map::new()).unwrap().is_empty());
    }

    #[test]
    fn two_of_three_claimed_gives_both_back_and_holds_nothing() {
        let home = scratch();
        let manifest = fake(home.dir.path());
        let mut other = Ledger::default();
        claim_party(
            &manifest,
            "T-OTHER",
            "a",
            &["tablet".to_string()],
            &[],
            &mut other,
        )
        .expect("someone else holds the tablet");

        let mut ledger = Ledger::default();
        let wanted = ["phone-old", "phone-new", "tablet"].map(String::from);
        let why = claim_party(&manifest, "T-1", "a", &wanted, &[], &mut ledger).unwrap_err();
        assert!(why.contains("tablet") && why.contains("held"), "{why}");
        assert!(
            ledger.claims.is_empty(),
            "both phones were given back: {:?}",
            ledger.claims
        );
        let again = claim_party(
            &manifest,
            "T-2",
            "a",
            &["phone-old".to_string(), "phone-new".to_string()],
            &[],
            &mut Ledger::default(),
        );
        assert!(again.is_ok(), "the phones are free again: {again:?}");
    }

    #[test]
    fn a_whole_party_is_claimed_released_and_claimed_again() {
        let home = scratch();
        let manifest = fake(home.dir.path());
        let mut ledger = Ledger::default();
        let wanted = ["d1", "d2"].map(String::from);
        let held = claim_party(
            &manifest,
            "T-1",
            "a",
            &wanted,
            &["client.device".to_string()],
            &mut ledger,
        )
        .unwrap();
        assert_eq!(held.len(), 2);
        assert_eq!(ledger.claimed_keys(), ["client.device"]);
        assert!(release(&manifest, "T-1", &held, &mut ledger).is_empty());
        assert!(ledger.claims.is_empty());
        assert!(claim_party(&manifest, "T-2", "a", &wanted, &[], &mut Ledger::default()).is_ok());
    }

    #[test]
    fn what_is_prepared_and_acted_is_undone_newest_first_and_leaves_the_ledger_clear() {
        let home = scratch();
        let manifest = fake(home.dir.path());
        let mut ledger = Ledger::default();
        let before = provider::call(
            &manifest,
            Op::Identify,
            Request {
                instance: "a".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut effects = prepare(
            &manifest,
            "T-1",
            "a",
            &[("route.lane".to_string(), "lane-x".to_string())],
            None,
            &mut ledger,
            "now",
        )
        .unwrap();
        effects.extend(
            act(
                &manifest,
                "T-1",
                "a",
                &json!({"order": "1"}),
                &mut ledger,
                "now",
            )
            .unwrap(),
        );
        assert_eq!(ledger.holds_task().len(), effects.len());
        assert!(compensate(&manifest, "T-1", &effects, &mut ledger).is_empty());
        assert!(ledger.holds_task().is_empty(), "{:?}", ledger.holds_task());
        let after = provider::call(
            &manifest,
            Op::Identify,
            Request {
                instance: "a".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            after.facts["route.lane"].value,
            before.facts["route.lane"].value
        );
    }
}
