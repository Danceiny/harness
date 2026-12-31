//! What one engineer knows, passed on to others once the human says so. It can be taken back. This writes to
//! engineers on this machine; an `@` name is on another one, and is reached through [`crate::exchange`].
//!
//! A lesson is a rule: it goes with the run that showed it works, and shows whether the mistake came back
//! over there. A memory is a fact: it goes with where it is from, and shows whether it is still the same.
//!
//! What goes over is knowledge, never a layer: whoever receives it still has to do the work.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::bail;
use crate::evidence;
use crate::exchange::{self, Given, Kind};
use crate::journal;
use crate::machine;
use crate::memory::{self, Lesson, MemoryMeta, Origin, EVERYWHERE};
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
    for name in to
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "all")
    {
        // Asked of the list, not of the disk: a name is not a path.
        if !machine::names().iter().any(|known| known == name) {
            bail!("no engineer named `{name}` on this machine (`harness engineer list`)");
        }
        let home = machine::engineer_home(name);
        if is_mine(&home) {
            bail!("{name} is the one passing it on");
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

/// Who gets it: homes on this machine, and the ids of engineers on others (`@bob`).
pub(crate) fn receivers(to: &str) -> Result<(Vec<(String, PathBuf)>, BTreeSet<String>)> {
    let (here, there) = exchange::addressed(to)?;
    let homes = if here.is_empty() && !there.is_empty() {
        Vec::new()
    } else {
        homes(&here)?
    };
    Ok((homes, there))
}

fn lesson_given(lesson: &Lesson) -> Given {
    Given {
        kind: Kind::Lesson,
        name: lesson.id.clone(),
        text: lesson.text.clone(),
        project: lesson.project.clone(),
        ..Default::default()
    }
}

fn memory_given(meta: &MemoryMeta) -> Given {
    Given {
        kind: Kind::Memory,
        name: meta.name.clone(),
        text: meta.text.clone(),
        project: meta.project.clone(),
        sort: meta.kind.clone(),
        proof: util::one_line(&meta.source, 300),
        ..Default::default()
    }
}

fn applies(project: &str) -> String {
    if project == EVERYWHERE {
        "in every project".to_string()
    } else {
        format!("in {project}")
    }
}

fn my_lesson(id: &str) -> Result<Lesson> {
    let found = memory::lessons_in(&paths::home())
        .into_iter()
        .find(|lesson| lesson.id == id);
    found.ok_or_else(|| HarnessError::new(format!("no lesson {id} (see `harness lesson list`)")))
}

/// Pass a lesson on. `by` is the human's word; without it nothing is written, and the refusal shows what
/// the human would be saying yes to.
pub fn share(project: &Project, id: &str, to: &str, run: &str, by: &str) -> Result<Vec<String>> {
    let lesson = my_lesson(id)?;
    if let Some(from) = &lesson.from {
        bail!("{id} came from {}: whoever learned it passes it on, so that it can be taken back in one place", from.engineer);
    }
    let (homes, there) = receivers(to)?;
    if run.is_empty() {
        bail!("name the run that shows the rule works: `--run E-…` (`harness prove -- <command>` makes one)");
    }
    let found = evidence::load_anywhere(project, run)?;
    if found.evidence.exit_code != 0 || found.evidence.timed_out {
        bail!(
            "{run} did not pass: `{}` ended with {}",
            found.evidence.command,
            found.evidence.exit_code
        );
    }
    let names: Vec<String> = homes
        .iter()
        .map(|(name, _)| name.clone())
        .chain(there.iter().map(|id| format!("@{id}")))
        .collect();
    let applies = applies(&lesson.project);
    if by.is_empty() {
        return Err(HarnessError::refused(format!(
            "passing a lesson on is the human's to say. Show them this, then name their message (--from M-n):\n  \
             {id}: {}\n  to {}, {applies}\n  shown by {run}: `{}`{}",
            lesson.text,
            names.join(", "),
            found.evidence.command,
            exchange::leaves(&there)
        )));
    }
    let me = machine::current()?;
    let mut said = Vec::new();
    for (name, home) in &homes {
        let origin = Origin {
            engineer: me.clone(),
            lesson: id.to_string(),
            run: run.to_string(),
            by: by.to_string(),
        };
        match memory::give_lesson(home, &lesson.text, &lesson.project, origin)? {
            Err(known) => {
                said.push(format!("{name} knows it already ({known})."));
                continue;
            }
            Ok(fresh) => said.push(format!("{name} has it as {fresh}, {applies}.")),
        }
        note("lesson.share", id, name, by);
    }
    said.extend(exchange::give(Given {
        to: there,
        proof: run.to_string(),
        by: by.to_string(),
        ..lesson_given(&lesson)
    })?);
    said.push(format!(
        "How it does there: `harness lesson shared`. Take it back: `harness lesson withdraw {id}`."
    ));
    Ok(said)
}

pub(crate) fn note(kind: &str, id: &str, name: &str, by: &str) {
    journal::log(
        kind,
        None,
        vec![
            ("lesson", Value::from(id)),
            ("engineer", Value::from(name)),
            ("by", Value::from(by)),
        ],
    );
}

/// What to call it over there: never the name of something of theirs.
pub(crate) fn free_name(me: &str, name: &str, theirs: &[String]) -> String {
    let mut names = std::iter::once(name.to_string())
        .chain((1..).map(|n| util::slugify(&format!("{me}-{n}-{name}"), 60)));
    names
        .find(|name| !theirs.contains(name))
        .unwrap_or_default()
}

/// Everybody here who may be looked at, and their home.
pub(crate) fn others() -> impl Iterator<Item = (String, PathBuf)> {
    let all = machine::names()
        .into_iter()
        .map(|name| (machine::engineer_home(&name), name));
    all.filter(|(home, _)| !is_mine(home) && worker::cross_org_refusal(home).is_none())
        .map(|(home, name)| (name, home))
}

/// Take my lesson back from everybody who got it from me. It works after I forgot the lesson myself.
pub fn withdraw(id: &str) -> Result<Vec<String>> {
    let me = machine::current()?;
    let mut said = Vec::new();
    for (name, home) in others() {
        let Some(held) = memory::drop_lesson(&home, &me, id)? else {
            continue;
        };
        let check = if held.promoted.is_empty() {
            String::new()
        } else {
            format!(
                " The check `{}` made from it stays in the project.",
                held.promoted
            )
        };
        said.push(format!("Taken back from {name} ({}).{check}", held.id));
        note("lesson.withdraw", id, &name, "");
    }
    said.extend(exchange::take_back(Kind::Lesson, id)?);
    if said.is_empty() {
        bail!("nobody here holds {id} from {me}");
    }
    Ok(said)
}

/// How many tasks this engineer closed since then, where the lesson applies.
pub(crate) fn closed_since(home: &Path, lesson: &Lesson) -> usize {
    let word = |line: &Value, key: &str| {
        line.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let lines = journal::all_in(home).into_iter().filter(|line| {
        word(line, "kind") == "closure"
            && word(line, "closed_at") >= lesson.created
            && (lesson.project == EVERYWHERE || word(line, "project") == lesson.project)
    });
    lines
        .map(|line| word(&line, "task"))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

/// What came of a lesson: how often it was noted again, the check it became, and the tasks closed since.
pub(crate) fn went(again: i64, check: &str, closed: usize) -> String {
    match (again, check, closed) {
        (0, "", 0) => "no task closed since, so nothing to go by".to_string(),
        (0, "", _) => format!("not noted again in {closed} task(s) closed since"),
        (0, check, _) => format!("now the check `{check}`"),
        (again, "", _) => format!("came back {again} time(s) in {closed} task(s) closed since: words did not help, make it a check"),
        (again, check, _) => format!("came back {again} time(s), now the check `{check}`"),
    }
}

/// Each lesson I passed on, who holds it, and whether the mistake came back there.
pub fn page() -> Result<String> {
    let me = machine::current()?;
    let mut held: Vec<(String, String, String)> = Vec::new();
    for (name, home) in others() {
        for lesson in memory::lessons_in(&home) {
            let Some(from) = lesson.from.as_ref().filter(|from| from.engineer == me) else {
                continue;
            };
            let closed = closed_since(&home, &lesson);
            let went = went(lesson.count - 1, &lesson.promoted, closed);
            held.push((
                from.lesson.clone(),
                lesson.text.clone(),
                format!(
                    "  {name} ({}, since {}): {went}",
                    lesson.id,
                    lesson.created.get(..10).unwrap_or("")
                ),
            ));
        }
    }
    let mine = memory::lessons_in(&paths::home());
    held.extend(exchange::rows(Kind::Lesson, &|id| {
        mine.iter().find(|lesson| lesson.id == id).map(lesson_given)
    })?);
    if held.is_empty() {
        return Ok(
            "Nothing passed on yet: `harness lesson share L-n --to <engineer> --run E-…`"
                .to_string(),
        );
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
    out.push(
        "\"Not noted again\" means that nobody wrote it down again, not that the lesson is why."
            .to_string(),
    );
    Ok(out.join("\n"))
}

/// My memory as another home holds it. Rewritten over there it is theirs, and no longer found here.
fn copied(home: &Path, me: &str, name: &str) -> Option<MemoryMeta> {
    let from = format!("{me}/{name}");
    memory::memories_in(home)
        .into_iter()
        .find(|meta| meta.from == from)
}

/// Pass a memory on, or bring the copies up to date with it. `by` is the human's word, as for a lesson.
pub fn share_memory(name: &str, to: &str, by: &str) -> Result<Vec<String>> {
    let mine = memory::recall(name)?;
    if let Some((engineer, _)) = mine.from.split_once('/') {
        bail!("{name} came from {engineer}: whoever noted it passes it on, so that it can be taken back in one place");
    }
    if mine.kind == "user" {
        return Err(HarnessError::refused(format!(
            "{name} is about a person (type user): it stays with the engineer who was told"
        )));
    }
    let (homes, there) = receivers(to)?;
    let applies = applies(&mine.project);
    if by.is_empty() {
        let names: Vec<String> = homes
            .iter()
            .map(|(name, _)| name.clone())
            .chain(there.iter().map(|id| format!("@{id}")))
            .collect();
        return Err(HarnessError::refused(format!(
            "passing a memory on is the human's to say. Show them this, then name their message (--from M-n):\n  \
             {name}: {}\n  to {}, {applies}\n  noted {}, {}{}",
            mine.text,
            names.join(", "),
            mine.updated.get(..10).unwrap_or("at an unknown time"),
            if mine.source.is_empty() { "and nobody wrote down where it is from".to_string() } else { format!("from {}", mine.source) },
            exchange::leaves(&there)
        )));
    }
    let me = machine::current()?;
    let mut said = Vec::new();
    for (engineer, home) in &homes {
        let _guard = util::locked(&home.join(paths::MEMORY), util::LOCK_TIMEOUT)?;
        let held = copied(home, &me, name);
        if held
            .as_ref()
            .is_some_and(|held| held.text == mine.text && held.project == mine.project)
        {
            said.push(format!("{engineer} has it already."));
            continue;
        }
        let as_name = match &held {
            Some(held) => held.name.clone(),
            None => {
                let theirs: Vec<String> = memory::memories_in(home)
                    .into_iter()
                    .map(|meta| meta.name)
                    .collect();
                free_name(&me, name, &theirs)
            }
        };
        let copy = MemoryMeta {
            name: as_name,
            from: format!("{me}/{name}"),
            updated: util::iso(util::now()),
            ..mine.clone()
        };
        memory::put_in(home, &copy)?;
        let what = if held.is_some() {
            "is up to date with"
        } else {
            "has it as"
        };
        said.push(format!("{engineer} {what} {}, {applies}.", copy.name));
        note("memory.share", name, engineer, by);
    }
    said.extend(exchange::give(Given {
        to: there,
        by: by.to_string(),
        ..memory_given(&mine)
    })?);
    said.push(format!(
        "Who holds it: `harness memory shared`. Take it back: `harness memory withdraw {name}`."
    ));
    Ok(said)
}

/// Take my memory back from everybody who holds it as I gave it.
pub fn withdraw_memory(name: &str) -> Result<Vec<String>> {
    let me = machine::current()?;
    let mut said = Vec::new();
    for (engineer, home) in others() {
        if copied(&home, &me, name).is_none() {
            continue;
        }
        let _guard = util::locked(&home.join(paths::MEMORY), util::LOCK_TIMEOUT)?;
        let Some(held) = copied(&home, &me, name) else {
            continue;
        };
        std::fs::remove_file(&held.path)?;
        said.push(format!("Taken back from {engineer} ({}).", held.name));
        note("memory.withdraw", name, &engineer, "");
    }
    said.extend(exchange::take_back(Kind::Memory, name)?);
    if said.is_empty() {
        bail!("nobody here holds {name} from {me}");
    }
    Ok(said)
}

/// Each memory I passed on, who holds it, and whether it is still what I know.
pub fn memories_page() -> Result<String> {
    let me = machine::current()?;
    let mine = memory::memories_in(&paths::home());
    let mut rows = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (engineer, home) in others() {
        for held in memory::memories_in(&home) {
            let Some(name) = held.from.strip_prefix(&format!("{me}/")) else {
                continue;
            };
            let now = match mine.iter().find(|meta| meta.name == name) {
                None => format!("you no longer hold it: `harness memory withdraw {name}`"),
                Some(meta) if meta.text != held.text || meta.project != held.project => {
                    format!(
                        "you changed yours since: `harness memory share {name} --to {engineer}`"
                    )
                }
                Some(_) => "the same as yours".to_string(),
            };
            rows.entry(name.to_string()).or_default().push(format!(
                "  {engineer} ({}, since {}): {now}",
                held.name,
                held.updated.get(..10).unwrap_or("")
            ));
        }
    }
    exchange::merge(
        &mut rows,
        exchange::rows(Kind::Memory, &|name| {
            mine.iter().find(|meta| meta.name == name).map(memory_given)
        })?,
    );
    if rows.is_empty() {
        return Ok(
            "Nothing passed on yet: `harness memory share <name> --to <engineer>`".to_string(),
        );
    }
    Ok(rows
        .into_iter()
        .flat_map(|(name, held)| std::iter::once(name).chain(held))
        .collect::<Vec<_>>()
        .join("\n"))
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
            std::fs::write(
                at.join("engineer.toml"),
                format!("[engineer]\nid = \"{name}\"\n"),
            )
            .unwrap();
            let record = json!({"schema": "harness.worker/v1", "id": name, "org": org, "owner": name, "engineer": name, "executions": []});
            std::fs::write(at.join("worker.json"), record.to_string()).unwrap();
        }
        home.set_more("HARNESS_ENGINEER", who[0].0);
    }

    fn ran(project: &Project, command: &str) -> String {
        evidence::run_recorded(
            project,
            &evidence::CommandSpec::Shell(command.to_string()),
            "",
            "",
            None,
            &[],
            false,
            None,
        )
        .unwrap()
        .id
    }

    #[test]
    fn a_lesson_goes_over_with_its_proof_once_the_human_says_so_and_comes_back() {
        let mut home = Home::new("share-");
        engineers(
            &mut home,
            &[
                ("ada", "one"),
                ("bob", "one"),
                ("cy", "one"),
                ("eve", "two"),
            ],
        );
        home.set_more("HARNESS_NOW", "2026-12-25T08:00:00Z");
        let project = Project::new(home.machine().join("repo"));
        std::fs::create_dir_all(&project.root).unwrap();
        let (passed, failed) = (ran(&project, "true"), ran(&project, "false"));
        let machine = home.machine();
        let at = |name: &str| engineer_dir(&machine, name);
        let (learned, _) = memory::learn("Round once, at the end", "shop", "", "").unwrap();

        let refused = |to: &str, run: &str, by: &str| {
            share(&project, "L-1", to, run, by).unwrap_err().message
        };
        assert!(refused("bob", "", "M-1").contains("--run"));
        assert!(refused("bob", &failed, "M-1").contains("did not pass"));
        assert!(refused("eve", &passed, "M-1").contains("cross-organization"));
        assert!(refused("ada", &passed, "M-1").contains("passing it on"));
        assert!(refused("../ada", &passed, "M-1").contains("no engineer named"));
        let shown = refused("bob", &passed, "");
        assert!(
            shown.contains("Round once, at the end")
                && shown.contains("to bob, in shop")
                && shown.contains("`true`"),
            "{shown}"
        );
        assert!(
            memory::lessons_in(&at("bob")).is_empty(),
            "nothing goes over before the human says so"
        );

        let said = share(&project, "L-1", "all", &passed, "M-1")
            .unwrap()
            .join("\n");
        assert!(
            said.contains("bob has it as L-1, in shop.")
                && said.contains("cy has it")
                && !said.contains("eve"),
            "{said}"
        );
        let held = memory::lessons_in(&at("bob")).remove(0);
        assert_eq!(
            (held.text, held.project, held.task),
            (learned.text, "shop".to_string(), String::new())
        );
        assert_eq!(
            held.from.unwrap(),
            Origin {
                engineer: "ada".into(),
                lesson: "L-1".into(),
                run: passed.clone(),
                by: "M-1".into()
            }
        );
        assert!(
            share(&project, "L-1", "bob", &passed, "M-1").unwrap()[0].contains("knows it already")
        );

        // What came of it: bob closed a task without it, cy wrote it down again.
        for (name, project) in [("bob", "shop"), ("bob", "other")] {
            let line = json!({"kind": "closure", "task": format!("T-{project}"), "project": project, "closed_at": "2026-12-26T08:00:00Z"});
            std::fs::create_dir_all(at(name).join("journal")).unwrap();
            util::append_jsonl(&at(name).join("journal/2026-12.jsonl"), &line).unwrap();
        }
        home.set_more("HARNESS_ENGINEER", "cy");
        assert!(
            memory::learn("round once at the end!", "shop", "", "")
                .unwrap()
                .1
        );
        assert!(memory::for_brief_lessons("shop", 5)[0].ends_with("(L-1, from ada)"));
        assert!(share(&project, "L-1", "bob", &passed, "M-1")
            .unwrap_err()
            .message
            .contains("came from ada"));
        assert!(
            withdraw("L-1").is_err(),
            "only whoever passed it on takes it back"
        );
        home.set_more("HARNESS_ENGINEER", "ada");
        let page = page().unwrap();
        assert!(
            page.contains("bob (L-1, since 2026-12-25): not noted again in 1 task(s) closed since"),
            "{page}"
        );
        assert!(
            page.contains("cy (L-1, since 2026-12-25): came back 1 time(s)"),
            "{page}"
        );

        memory::unlearn("L-1").unwrap();
        assert_eq!(withdraw("L-1").unwrap().len(), 2);
        assert!(
            memory::lessons_in(&at("bob")).is_empty() && memory::lessons_in(&at("cy")).is_empty()
        );
        assert!(withdraw("L-1").is_err());
    }

    #[test]
    fn a_memory_goes_over_says_when_it_is_out_of_date_and_never_over_theirs() {
        let mut home = Home::new("share-memory-");
        engineers(
            &mut home,
            &[
                ("ada", "one"),
                ("bob", "one"),
                ("cy", "one"),
                ("eve", "two"),
            ],
        );
        home.set_more("HARNESS_NOW", "2026-12-25T08:00:00Z");
        let machine = home.machine();
        let of = |name: &str| memory::memories_in(&engineer_dir(&machine, name));
        memory::remember(
            "Staging resets at 02:00 UTC",
            "reference",
            "staging",
            "shop",
            "M-3",
        )
        .unwrap();
        memory::remember("Likes short answers", "user", "style", "", "M-4").unwrap();
        home.set_more("HARNESS_ENGINEER", "cy");
        memory::remember("My own staging notes", "project", "staging", "", "").unwrap();
        home.set_more("HARNESS_ENGINEER", "ada");

        let refused =
            |name: &str, to: &str, by: &str| share_memory(name, to, by).unwrap_err().message;
        assert!(refused("style", "bob", "M-9").contains("about a person"));
        assert!(refused("staging", "eve", "M-9").contains("cross-organization"));
        let shown = refused("staging", "bob", "");
        assert!(
            shown.contains(
                "Staging resets at 02:00 UTC\n  to bob, in shop\n  noted 2026-12-25, from M-3"
            ),
            "{shown}"
        );
        assert!(
            of("bob").is_empty(),
            "nothing goes over before the human says so"
        );

        let said = share_memory("staging", "all", "M-9").unwrap().join("\n");
        assert!(
            said.contains("bob has it as staging, in shop.")
                && said.contains("cy has it as ada-1-staging")
                && !said.contains("eve"),
            "{said}"
        );
        let (held, theirs) = (of("bob").remove(0), of("cy"));
        assert_eq!(
            (held.from.as_str(), held.source.as_str(), held.kind.as_str()),
            ("ada/staging", "M-3", "reference")
        );
        assert!(
            theirs
                .iter()
                .any(|meta| meta.name == "staging" && meta.text == "My own staging notes"),
            "{theirs:?}"
        );
        assert_eq!(
            share_memory("staging", "bob", "M-9").unwrap()[0],
            "bob has it already."
        );

        // It changes: the copies say so until they are brought up to date.
        memory::remember(
            "Staging resets at 04:00 UTC",
            "reference",
            "staging",
            "shop",
            "M-5",
        )
        .unwrap();
        assert!(memories_page()
            .unwrap()
            .contains("bob (staging, since 2026-12-25): you changed yours since"));
        assert!(share_memory("staging", "all", "M-9").unwrap()[1]
            .contains("cy is up to date with ada-1-staging"));
        assert!(of("bob")[0].text.contains("04:00") && of("cy").len() == 2);

        home.set_more("HARNESS_ENGINEER", "bob");
        assert_eq!(
            memory::for_brief("shop", "", 4, 480),
            ["Staging resets at 04:00 UTC (staging, from ada)"]
        );
        assert!(refused("staging", "cy", "M-9").contains("came from ada"));
        assert!(
            withdraw_memory("staging").is_err(),
            "only whoever passed it on takes it back"
        );
        // Rewritten by whoever got it, it is theirs, and stays when the other is taken back.
        memory::remember(
            "Staging never resets for us",
            "reference",
            "staging",
            "shop",
            "",
        )
        .unwrap();
        home.set_more("HARNESS_ENGINEER", "ada");
        memory::forget("staging").unwrap();
        let page = memories_page().unwrap();
        assert!(
            page.contains("cy (ada-1-staging, since 2026-12-25): you no longer hold it")
                && !page.contains("bob"),
            "{page}"
        );
        assert_eq!(
            withdraw_memory("staging").unwrap(),
            ["Taken back from cy (ada-1-staging)."]
        );
        assert_eq!((of("bob").len(), of("cy").len()), (1, 1));
    }
}
