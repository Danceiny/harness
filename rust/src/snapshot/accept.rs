//! What a person may do to a task's acceptance from the desktop, and the guard on doing it.
//!
//! The commands are the ordinary ones. The desktop names the acceptance it showed, and the guard
//! refuses when nobody who may speak for the human is asking, when the asker is not the user's own
//! registered `desktop` channel, or when that acceptance has moved.
use std::path::Path;

use serde_json::{json, Value};

use crate::paths::Project;
use crate::tasks::{self, Item, Task};
use crate::util::{self, HarnessError, Moment, Result};
use crate::{auth, commands, contract, handoff};

/// The environment variable that carries the revision the desktop showed.
pub const SHOWN: &str = "HARNESS_DESKTOP_ACCEPT";

/// Names the task, its last verdicts, its handoff and the tree it stands on.
pub fn revision(task: &Task) -> String {
    let root = Path::new(&task.root);
    let last = tasks::last_verdicts(root, task);
    let notes = std::fs::read_to_string(handoff::path_for(task)).unwrap_or_default();
    let seen = json!([
        task,
        last,
        notes,
        util::git_branch(root),
        tasks::content_unwritten(root, task),
    ]);
    util::digest(&seen.to_string(), 32)
}

/// The acceptance of an open task, with what the desktop may do about each item.
pub fn describe(task: &Task, moment: Moment) -> Value {
    let mut acceptance = super::open_acceptance(task, moment);
    let root = Path::new(&task.root);
    if task.root.is_empty() || !root.is_absolute() || !root.is_dir() {
        acceptance["accept"] = json!({"revision": "", "missing": true});
        return acceptance;
    }
    let last = tasks::last_verdicts(root, task);
    let verdicts = last
        .as_ref()
        .and_then(|last| last["results"].as_array())
        .cloned()
        .unwrap_or_default();
    let terms = contract::in_force(&Project::new(root));
    let current = acceptance["tree"] == "same";
    if let Some(items) = acceptance["items"].as_array_mut() {
        for item in items {
            let id = item["id"].as_str().unwrap_or_default().to_string();
            let detail = verdicts
                .iter()
                .find(|verdict| verdict["id"] == id.as_str())
                .and_then(|verdict| verdict["detail"].as_str())
                .unwrap_or_default()
                .to_string();
            let own = task.dod.iter().find(|own| own.id == id);
            let act = match own {
                Some(own) => own_act(own, root),
                None if item["source"] == "project" => project_act(task, &id, &terms["items"][&id]),
                None if item["source"] == "generic" => generic_act(&id, &detail, current),
                None => Value::Null,
            };
            item["detail"] = json!(detail);
            if !act.is_null() {
                item["act"] = act;
            }
        }
    }
    let mut owed = handoff::put_down_problems(root, task);
    if !handoff::path_for(task).is_file() {
        owed.push("the handoff is missing".to_string());
    }
    acceptance["accept"] = json!({
        "revision": revision(task),
        "missing": false,
        "branch": util::git_branch(root),
        "handoff": owed,
    });
    acceptance
}

fn own_act(item: &Item, root: &Path) -> Value {
    if !item.check.is_empty() {
        return json!({"kind": "command", "check": item.check, "waive": true});
    }
    if let Some(review) = &item.review {
        if !review.producer.is_empty() {
            return json!({"kind": "cli", "reason": "reviewer", "about": review.file, "waive": false});
        }
    }
    if !item.on.is_empty() {
        return json!({"kind": "cli", "reason": "on", "about": tasks::wanted_text(&item.on), "waive": true});
    }
    if let Some(review) = &item.review {
        if !review.is_current(root) {
            return json!({"kind": "cli", "reason": "stale", "about": review.file, "waive": true});
        }
        return json!({"kind": "review", "review": review.digest, "about": review.file, "waive": true});
    }
    json!({"kind": "manual", "waive": true})
}

fn project_act(task: &Task, id: &str, extra: &Value) -> Value {
    let text = |key: &str| extra[key].as_str().unwrap_or_default().trim().to_string();
    let (check, signer) = (text("run"), text("signer"));
    if !signer.is_empty() && tasks::project_sign_state(task, id, extra) != tasks::SignState::Valid {
        return json!({"kind": "sign", "signer": signer, "check": check, "waive": false});
    }
    if !check.is_empty() {
        return json!({"kind": "command", "check": check, "waive": false});
    }
    Value::Null
}

fn generic_act(id: &str, detail: &str, current: bool) -> Value {
    if id != "reviewed" && id != crate::loosened::ITEM {
        return Value::Null;
    }
    match review_digest(detail) {
        Some(digest) if current => {
            json!({"kind": "review", "review": digest, "about": detail, "waive": false})
        }
        _ => Value::Null,
    }
}

/// The digest a failing review verdict asks for. Reading it from the verdict keeps the reader from
/// writing what computing it again would.
fn review_digest(detail: &str) -> Option<&str> {
    let (_, rest) = detail.rsplit_once("--review ")?;
    let digest = rest.split_whitespace().next()?;
    (!digest.is_empty() && digest.chars().all(|c| c.is_ascii_hexdigit())).then_some(digest)
}

/// The channel that is allowed to carry acceptance writes from the desktop: the one the human
/// registered with `harness auth channel desktop`. Approving is not enough; another bridge's name
/// (`phone`, a chat channel) is refused here.
const DESKTOP_CHANNEL: &str = "channel:desktop";

fn needs_desktop_channel() -> HarnessError {
    HarnessError::refused(
        "Accepting a task from the desktop needs the registered `desktop` channel: run \
         `harness auth channel desktop` in your own terminal.",
    )
}

/// Refuse a desktop action that is not the human's, or is about an acceptance no longer shown.
pub fn guard(task: &Task, named: &str) -> Result<()> {
    let Ok(shown) = std::env::var(SHOWN) else {
        return Ok(());
    };
    let relay = auth::relay_channel();
    if relay != DESKTOP_CHANNEL {
        // An agent session gets its own refusal; anybody else asking without the user's own
        // registered `desktop` channel is told how to register it. Another registered channel
        // (e.g. `phone`, or a chat bridge) is deliberately not enough.
        if crate::commands::is_agent() || !auth::agent_origin().is_empty() {
            commands::human("Accepting a task from the desktop")?;
        }
        return Err(needs_desktop_channel());
    }
    let channel = commands::human("Accepting a task from the desktop")?;
    if channel != DESKTOP_CHANNEL {
        return Err(needs_desktop_channel());
    }
    if named != task.id {
        crate::bail!("Name the task by its full id.");
    }
    task.require_unarchived()?;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) || task.closed.is_some() {
        return Err(HarnessError::refused(format!(
            "{} is already {}. Refresh and read it again.",
            task.id, task.state
        )));
    }
    let root = util::realpath(Path::new(&task.root));
    let here = std::env::current_dir().map(|dir| util::realpath(&dir))?;
    if task.root.is_empty() || !root.is_dir() || here != root {
        return Err(HarnessError::refused(format!(
            "{} is accepted from its own folder: {}. Refresh and read it again.",
            task.id, task.root
        )));
    }
    if let Some(project) = commands::maybe_project() {
        if !root.starts_with(util::realpath(&project.root)) {
            return Err(HarnessError::refused(format!(
                "{} belongs to another project than this command was given. Refresh and read it again.",
                task.id
            )));
        }
    }
    if shown.is_empty() || shown != revision(task) {
        return Err(HarnessError::refused(
            "This task or its code changed since it was shown. Refresh and read it again.",
        ));
    }
    // It was asked of this command alone: nothing this command starts is asked it again.
    std::env::remove_var(SHOWN);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_is_offered_only_with_the_digest_of_the_current_tree() {
        let detail =
            "code changed. `harness dod attest reviewed -t T-1 --review 00ab12 --evidence \"x\"`";
        assert_eq!(generic_act("reviewed", detail, true)["review"], "00ab12");
        assert!(generic_act("reviewed", detail, false).is_null());
        assert!(generic_act("reviewed", "read: fine", true).is_null());
        assert!(generic_act("verify", detail, true).is_null());
    }

    #[test]
    fn a_command_item_cannot_be_confirmed_by_hand() {
        let item = Item {
            check: "make test".into(),
            ..Default::default()
        };
        assert_eq!(own_act(&item, Path::new("/"))["kind"], "command");
        assert_eq!(own_act(&Item::default(), Path::new("/"))["kind"], "manual");
    }
}
