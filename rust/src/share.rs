//! A lesson one engineer learned, passed on to others on this machine: with the run that showed it works,
//! once the human says so. It can be taken back, and it shows whether the mistake came back over there.
//!
//! What goes over is knowledge, never a layer: whoever receives it still has to do the work.
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::bail;
use crate::evidence;
use crate::journal;
use crate::machine;
use crate::memory::{self, Lesson, Origin, EVERYWHERE};
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};
use crate::worker;

fn is_mine(home: &Path) -> bool {
    util::realpath(home) == util::realpath(&paths::home())
}

/// The homes a list of names stands for. `all` is everybody else here who works for the same organization.
fn homes(to: &str) -> Result<Vec<(String, PathBuf)>> {
    let mut homes = Vec::new();
    if to.trim() == "all" {
        homes.extend(others());
    }
    for name in to.split(',').map(str::trim).filter(|name| !name.is_empty() && *name != "all") {
        // Asked of the list, not of the disk: a name is not a path.
        if !machine::names().iter().any(|known| known == name) {
            bail!("no engineer named `{name}` on this machine (`harness engineer list`)");
        }
        let home = machine::engineer_home(name);
        if is_mine(&home) {
            bail!("{name} is the engineer who learned it");
        }
        if let Some(reason) = worker::cross_org_refusal(&home) {
            return Err(HarnessError::refused(reason));
        }
        if !homes.iter().any(|(known, _)| known == name) {
            homes.push((name.to_string(), home));
        }
    }
    if homes.is_empty() {
        bail!("say who gets it: `--to <engineer>`, several with commas, or `--to all` (nobody else here can)");
    }
    Ok(homes)
}

fn my_lesson(id: &str) -> Result<Lesson> {
    let found = memory::lessons_in(&paths::home()).into_iter().find(|lesson| lesson.id == id);
    found.ok_or_else(|| HarnessError::new(format!("no lesson {id} (see `harness lesson list`)")))
}

/// My lesson as another home holds it.
fn copy(home: &Path, me: &str, id: &str) -> Option<Lesson> {
    memory::lessons_in(home).into_iter().find(|lesson| lesson.from.as_ref().is_some_and(|from| from.engineer == me && from.lesson == id))
}

/// Pass a lesson on. `by` is the human's word; without it nothing is written, and the refusal shows what
/// the human would be saying yes to.
pub fn share(project: &Project, id: &str, to: &str, run: &str, by: &str) -> Result<Vec<String>> {
    let lesson = my_lesson(id)?;
    if let Some(from) = &lesson.from {
        bail!("{id} came from {}: whoever learned it passes it on, so that it can be taken back in one place", from.engineer);
    }
    let homes = homes(to)?;
    if run.is_empty() {
        bail!("name the run that shows the rule works: `--run E-…` (`harness prove -- <command>` makes one)");
    }
    let found = evidence::load_anywhere(project, run)?;
    if found.evidence.exit_code != 0 || found.evidence.timed_out {
        bail!("{run} did not pass: `{}` ended with {}", found.evidence.command, found.evidence.exit_code);
    }
    let names: Vec<&str> = homes.iter().map(|(name, _)| name.as_str()).collect();
    let applies = if lesson.project == EVERYWHERE { "in every project".to_string() } else { format!("in {}", lesson.project) };
    if by.is_empty() {
        return Err(HarnessError::refused(format!(
            "passing a lesson on is the human's to say. Show them this, then name their message (--from M-n):\n  \
             {id}: {}\n  to {}, {applies}\n  shown by {run}: `{}`",
            lesson.text,
            names.join(", "),
            found.evidence.command
        )));
    }
    let me = machine::current()?;
    let mut said = Vec::new();
    for (name, home) in &homes {
        let path = home.join(paths::LESSONS);
        let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
        let theirs = memory::lessons_in(home);
        let known = |other: &&Lesson| other.digest == lesson.digest && (other.project == EVERYWHERE || other.project == lesson.project);
        if let Some(known) = theirs.iter().find(known) {
            said.push(format!("{name} knows it already ({}).", known.id));
            continue;
        }
        let fresh = memory::next_lesson(&path, &theirs);
        let origin = Origin { engineer: me.clone(), lesson: id.to_string(), run: run.to_string(), by: by.to_string() };
        util::append_jsonl(
            &path,
            &util::object(vec![
                ("ev", Value::from("add")),
                ("id", Value::from(fresh.as_str())),
                ("at", Value::from(util::iso(util::now()))),
                ("text", Value::from(lesson.text.as_str())),
                ("project", Value::from(lesson.project.as_str())),
                ("digest", Value::from(lesson.digest.as_str())),
                ("from", serde_json::to_value(&origin).map_err(|error| HarnessError::new(error.to_string()))?),
            ]),
        )?;
        said.push(format!("{name} has it as {fresh}, {applies}."));
        note("lesson.share", id, name, by);
    }
    said.push(format!("How it does there: `harness lesson shared`. Take it back: `harness lesson withdraw {id}`."));
    Ok(said)
}

fn note(kind: &str, id: &str, name: &str, by: &str) {
    journal::log(kind, None, vec![("lesson", Value::from(id)), ("engineer", Value::from(name)), ("by", Value::from(by))]);
}

/// Everybody here who may be looked at, and their home.
fn others() -> impl Iterator<Item = (String, PathBuf)> {
    let all = machine::names().into_iter().map(|name| (machine::engineer_home(&name), name));
    all.filter(|(home, _)| !is_mine(home) && worker::cross_org_refusal(home).is_none()).map(|(home, name)| (name, home))
}

/// Take my lesson back from everybody who got it from me. It works after I forgot the lesson myself.
pub fn withdraw(id: &str) -> Result<Vec<String>> {
    let me = machine::current()?;
    let mut said = Vec::new();
    for (name, home) in others() {
        if copy(&home, &me, id).is_none() {
            continue;
        }
        let path = home.join(paths::LESSONS);
        let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
        let Some(held) = copy(&home, &me, id) else { continue };
        let event = util::object(vec![
            ("ev", Value::from("rm")),
            ("id", Value::from(held.id.as_str())),
            ("at", Value::from(util::iso(util::now()))),
        ]);
        util::append_jsonl(&path, &event)?;
        let check = if held.promoted.is_empty() { String::new() } else { format!(" The check `{}` made from it stays in the project.", held.promoted) };
        said.push(format!("Taken back from {name} ({}).{check}", held.id));
        note("lesson.withdraw", id, &name, "");
    }
    if said.is_empty() {
        bail!("nobody here holds {id} from {me}");
    }
    Ok(said)
}

/// How many tasks this engineer closed since then, where the lesson applies.
fn closed_since(home: &Path, lesson: &Lesson) -> usize {
    let word = |line: &Value, key: &str| line.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let lines = journal::all_in(home).into_iter().filter(|line| {
        word(line, "kind") == "closure"
            && word(line, "closed_at") >= lesson.created
            && (lesson.project == EVERYWHERE || word(line, "project") == lesson.project)
    });
    lines.map(|line| word(&line, "task")).collect::<std::collections::BTreeSet<_>>().len()
}

/// Each lesson I passed on, who holds it, and whether the mistake came back there.
pub fn page() -> Result<String> {
    let me = machine::current()?;
    let mut held: Vec<(String, String, String)> = Vec::new();
    for (name, home) in others() {
        for lesson in memory::lessons_in(&home) {
            let Some(from) = lesson.from.as_ref().filter(|from| from.engineer == me) else { continue };
            let closed = closed_since(&home, &lesson);
            let went = match (lesson.count - 1, lesson.promoted.as_str(), closed) {
                (0, "", 0) => "no task closed since, so nothing to go by".to_string(),
                (0, "", _) => format!("not noted again in {closed} task(s) closed since"),
                (0, check, _) => format!("now the check `{check}`"),
                (again, "", _) => format!("came back {again} time(s) in {closed} task(s) closed since: words did not help, make it a check"),
                (again, check, _) => format!("came back {again} time(s), now the check `{check}`"),
            };
            held.push((from.lesson.clone(), lesson.text.clone(), format!("  {name} ({}, since {}): {went}", lesson.id, lesson.created.get(..10).unwrap_or(""))));
        }
    }
    if held.is_empty() {
        return Ok("Nothing passed on yet: `harness lesson share L-n --to <engineer> --run E-…`".to_string());
    }
    let number = |id: &str| id.trim_start_matches("L-").parse::<u64>().unwrap_or(0);
    held.sort_by_key(|(id, _, _)| number(id));
    let (mut out, mut last) = (Vec::new(), String::new());
    for (id, text, row) in held {
        if id != last {
            out.push(format!("{id} {}", util::one_line(&text, 200)));
            last = id;
        }
        out.push(row);
    }
    out.push("\"Not noted again\" means that nobody wrote it down again, not that the lesson is why.".to_string());
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    use crate::testutil::{engineer_dir, Home};

    fn engineers(home: &mut Home, who: &[(&str, &str)]) {
        for (name, org) in who {
            let at = engineer_dir(&home.machine(), name);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("engineer.toml"), format!("[engineer]\nid = \"{name}\"\n")).unwrap();
            let record = json!({"schema": "harness.worker/v1", "id": name, "org": org, "owner": name, "engineer": name, "executions": []});
            std::fs::write(at.join("worker.json"), record.to_string()).unwrap();
        }
        home.set_more("HARNESS_ENGINEER", who[0].0);
    }

    fn ran(project: &Project, command: &str) -> String {
        evidence::run_recorded(project, &evidence::CommandSpec::Shell(command.to_string()), "", "", None, &[], false, None).unwrap().id
    }

    #[test]
    fn a_lesson_goes_over_with_its_proof_once_the_human_says_so_and_comes_back() {
        let mut home = Home::new("share-");
        engineers(&mut home, &[("ada", "one"), ("bob", "one"), ("cy", "one"), ("eve", "two")]);
        home.set_more("HARNESS_NOW", "2026-12-25T08:00:00Z");
        let project = Project::new(home.machine().join("repo"));
        std::fs::create_dir_all(&project.root).unwrap();
        let (passed, failed) = (ran(&project, "true"), ran(&project, "false"));
        let machine = home.machine();
        let at = |name: &str| engineer_dir(&machine, name);
        let (learned, _) = memory::learn("Round once, at the end", "shop", "", "").unwrap();

        let refused = |to: &str, run: &str, by: &str| share(&project, "L-1", to, run, by).unwrap_err().message;
        assert!(refused("bob", "", "M-1").contains("--run"));
        assert!(refused("bob", &failed, "M-1").contains("did not pass"));
        assert!(refused("eve", &passed, "M-1").contains("cross-organization"));
        assert!(refused("ada", &passed, "M-1").contains("who learned it"));
        assert!(refused("../ada", &passed, "M-1").contains("no engineer named"));
        let shown = refused("bob", &passed, "");
        assert!(shown.contains("Round once, at the end") && shown.contains("to bob, in shop") && shown.contains("`true`"), "{shown}");
        assert!(memory::lessons_in(&at("bob")).is_empty(), "nothing goes over before the human says so");

        let said = share(&project, "L-1", "all", &passed, "M-1").unwrap().join("\n");
        assert!(said.contains("bob has it as L-1, in shop.") && said.contains("cy has it") && !said.contains("eve"), "{said}");
        let held = memory::lessons_in(&at("bob")).remove(0);
        assert_eq!((held.text, held.project, held.task), (learned.text, "shop".to_string(), String::new()));
        assert_eq!(held.from.unwrap(), Origin { engineer: "ada".into(), lesson: "L-1".into(), run: passed.clone(), by: "M-1".into() });
        assert!(share(&project, "L-1", "bob", &passed, "M-1").unwrap()[0].contains("knows it already"));

        // What came of it: bob closed a task without it, cy wrote it down again.
        for (name, project) in [("bob", "shop"), ("bob", "other")] {
            let line = json!({"kind": "closure", "task": format!("T-{project}"), "project": project, "closed_at": "2026-12-26T08:00:00Z"});
            std::fs::create_dir_all(at(name).join("journal")).unwrap();
            util::append_jsonl(&at(name).join("journal/2026-12.jsonl"), &line).unwrap();
        }
        home.set_more("HARNESS_ENGINEER", "cy");
        assert!(memory::learn("round once at the end!", "shop", "", "").unwrap().1);
        assert!(memory::for_brief_lessons("shop", 5)[0].ends_with("(L-1, from ada)"));
        assert!(share(&project, "L-1", "bob", &passed, "M-1").unwrap_err().message.contains("came from ada"));
        assert!(withdraw("L-1").is_err(), "only whoever passed it on takes it back");
        home.set_more("HARNESS_ENGINEER", "ada");
        let page = page().unwrap();
        assert!(page.contains("bob (L-1, since 2026-12-25): not noted again in 1 task(s) closed since"), "{page}");
        assert!(page.contains("cy (L-1, since 2026-12-25): came back 1 time(s)"), "{page}");

        memory::unlearn("L-1").unwrap();
        assert_eq!(withdraw("L-1").unwrap().len(), 2);
        assert!(memory::lessons_in(&at("bob")).is_empty() && memory::lessons_in(&at("cy")).is_empty());
        assert!(withdraw("L-1").is_err());
    }
}
