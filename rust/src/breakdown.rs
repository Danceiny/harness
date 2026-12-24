//! Work split into parts: who carries which acceptance item, what waits for what, and where it is late.
//!
//! A part is a fork that says which item of its parent it carries (`--carries`). A need is another task
//! that has to be done first. Nothing here is asked of a task nobody split.
use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::asks;
use crate::bail;
use crate::fundamentals;
use crate::position;
use crate::tasks::{self, layer_code, layer_rank, Task};
use crate::util::{self, Result};

fn parts<'a>(task: &Task, others: &'a [Task]) -> Vec<&'a Task> {
    others.iter().filter(|other| other.parent.as_deref() == Some(&task.id) && !other.carries.is_empty() && other.state != "cancelled").collect()
}

/// The acceptance items of a split task that no part carries, no command checks and nobody signed.
fn uncarried(task: &Task, parts: &[&Task]) -> Vec<String> {
    task.dod
        .iter()
        .filter(|item| item.check.is_empty() && !matches!(item.status.as_str(), "attested" | "waived"))
        .filter(|item| !parts.iter().any(|part| part.carries.contains(&item.id)))
        .map(|item| format!("{} {}", item.id, item.text))
        .collect()
}

/// Whether every item of a split task is carried and every part is done. None when it was not split.
pub fn verdict(task: &Task, others: &[Task]) -> Option<(bool, String)> {
    let parts = parts(task, others);
    if parts.is_empty() {
        return None;
    }
    let mut open: Vec<String> = uncarried(task, &parts).into_iter().map(|item| format!("nobody carries {item}")).collect();
    open.extend(parts.iter().filter(|part| part.state != "done").map(|part| format!("{} is {}", part.named(), part.state)));
    Some(if open.is_empty() {
        (true, format!("{} part(s) done", parts.len()))
    } else {
        (false, format!("{}. `harness task plan -t {}` shows the parts", open.join("; "), task.id))
    })
}

/// Say which items of its parent a fork carries.
pub fn carry(child: &mut Task, parent: &Task, items: &[String]) -> Result<()> {
    child.carries = known_items(parent, items)?;
    // The whole answers for its layer; a part owes what its own change calls for.
    child.layer.clear();
    tasks::note(child, &format!("carries {}", child.carries.join(", ")));
    tasks::save(child)
}

/// The ids as the parent keeps them; an id it does not have is refused, before anything is created.
pub fn known_items(parent: &Task, items: &[String]) -> Result<Vec<String>> {
    items
        .iter()
        .map(|wanted| match parent.dod.iter().find(|item| item.id.eq_ignore_ascii_case(wanted)) {
            Some(item) => Ok(item.id.clone()),
            None => bail!("{} has no item {} (`harness dod list -t {}`)", parent.id, wanted, parent.id),
        })
        .collect()
}

fn reaches(from: &str, wanted: &str, all: &[Task]) -> bool {
    let mut seen = BTreeSet::new();
    let mut next = vec![from.to_string()];
    while let Some(id) = next.pop() {
        if id == wanted {
            return true;
        }
        if seen.insert(id.clone()) {
            next.extend(all.iter().filter(|task| task.id == id).flat_map(|task| task.needs.clone()));
        }
    }
    false
}

/// `task` cannot start, or finish, before `other` is done. Returns what the dates already say against it.
pub fn need(task: &mut Task, other: &Task, drop: bool) -> Result<Option<String>> {
    if drop {
        if !task.needs.contains(&other.id) {
            bail!("{} does not wait for {}", task.id, other.id);
        }
        task.needs.retain(|id| id != &other.id);
        tasks::note(task, &format!("no longer needs {}", other.id));
        tasks::save(task)?;
        return Ok(None);
    }
    if reaches(&other.id, &task.id, &tasks::all_tasks()?) {
        bail!("{} already waits for {}: neither could start", other.id, task.id);
    }
    if !task.needs.contains(&other.id) {
        task.needs.push(other.id.clone());
        tasks::note(task, &format!("needs {} — {}", other.id, util::one_line(&other.title, 120)));
        tasks::save(task)?;
    }
    Ok(clash(task, other))
}

fn clash(task: &Task, other: &Task) -> Option<String> {
    let (mine, theirs) = (tasks::deadline_of(task)?, tasks::deadline_of(other)?);
    (other.state != "done" && theirs >= mine).then(|| {
        format!("{} is due {}, not before {}, which waits for it ({})", other.named(), day(theirs), task.named(), day(mine))
    })
}

fn day(moment: util::Moment) -> String {
    util::iso(moment).replace('T', " ").chars().take(16).collect()
}

fn is_open(task: &Task) -> bool {
    tasks::OPEN_STATES.contains(&task.state.as_str())
}

/// What makes one open task late, or likely to be.
fn risks(task: &Task, parent: Option<&Task>, all: &[Task]) -> Vec<String> {
    let now = util::now();
    let name = task.named();
    let mut found = Vec::new();
    match tasks::deadline_of(task) {
        Some(due) if due < now => found.push(format!("{} is {} late", name, util::human_delta(now - due))),
        Some(due) => {
            let half = util::parse_iso(&task.created).is_ok_and(|made| now - made > (due - made) / 2);
            let nothing = task.dod.len() > 1 && task.dod.iter().all(|item| item.status == "open");
            if half && nothing {
                found.push(format!("{}: more than half its time is gone and none of its {} items is settled", name, task.dod.len()));
            }
            if let Some(end) = parent.and_then(tasks::deadline_of).filter(|end| due > *end) {
                found.push(format!("{} is due {}, after the whole ({})", name, day(due), day(end)));
            }
        }
        None if parent.is_some() => found.push(format!("{} has no date", name)),
        None => {}
    }
    found.extend(all.iter().filter(|other| task.needs.contains(&other.id)).filter_map(|other| match other.state.as_str() {
        "cancelled" => Some(format!("{} waits for {}, which was cancelled", name, other.named())),
        _ => clash(task, other),
    }));
    found
}

/// Who has to answer before the task can go on.
fn waiting(task: &Task) -> Result<Vec<String>> {
    let now = util::now();
    let mut found = Vec::new();
    if let Some(blocked) = &task.blocked {
        found.push(format!("{}: {}", task.named(), util::one_line(&blocked.need, 160)));
    }
    for ask in asks::open(&task.id)? {
        let late = ask.by.as_deref().and_then(|by| util::parse_iso(by).ok()).filter(|by| *by < now);
        found.push(format!(
            "{}: {} ({}{}{}, {})",
            task.named(),
            ask.what,
            ask.who,
            late.map(|by| format!(", {} late", util::human_delta(now - by))).unwrap_or_default(),
            if ask.default.is_empty() { String::new() } else { format!("; meanwhile: {}", ask.default) },
            ask.id
        ));
    }
    Ok(found)
}

/// The parts that decide when the whole is done: the longest line of needs among the open ones.
fn longest<'a>(parts: &[&'a Task]) -> Vec<&'a Task> {
    fn line<'a>(task: &'a Task, parts: &[&'a Task]) -> Vec<&'a Task> {
        let before = parts.iter().filter(|other| task.needs.contains(&other.id)).map(|other| line(other, parts));
        let mut found = before.max_by_key(Vec::len).unwrap_or_default();
        found.push(task);
        found
    }
    let end = |line: &Vec<&Task>| line.last().and_then(|task| tasks::deadline_of(task));
    parts.iter().map(|part| line(part, parts)).max_by_key(|line| (line.len(), end(line))).unwrap_or_default()
}

fn section(lines: &mut Vec<String>, title: &str, found: Vec<String>) {
    if !found.is_empty() {
        lines.push(format!("\n## {title}"));
        lines.extend(found.into_iter().map(|line| format!("- {line}")));
    }
}

/// One task's parts, what decides the date, what is at risk and who has to answer.
pub fn plan(task: &Task) -> Result<String> {
    let all = tasks::all_tasks()?;
    let parts = parts(task, &all);
    let mut lines = vec![format!("# Plan: {}", task.named())];
    let name = |id: &String| all.iter().find(|task| task.id == *id).map_or(id.clone(), |task| format!("{} [{}]", task.title, task.state));
    section(&mut lines, "Parts", parts.iter().map(|part| {
        let needs: Vec<String> = part.needs.iter().map(name).collect();
        format!(
            "{} [{}] — {}, {}; carries {}{}",
            part.named(), part.state, part.owner,
            tasks::deadline_of(part).map_or("no date".to_string(), |due| format!("due {}", day(due))),
            part.carries.join(", "),
            if needs.is_empty() { String::new() } else { format!("; after {}", needs.join(", ")) }
        )
    }).collect());
    let open: Vec<&Task> = parts.iter().copied().filter(|part| is_open(part)).collect();
    let line = longest(&open);
    if line.len() > 1 {
        section(&mut lines, "What decides the date", vec![line.iter().map(|part| part.title.clone()).collect::<Vec<_>>().join(" → ")]);
    }
    let mut risky = if is_open(task) { risks(task, None, &all) } else { Vec::new() };
    risky.extend(open.iter().flat_map(|part| risks(part, Some(task), &all)));
    section(&mut lines, "At risk", risky);
    let mut answers = waiting(task)?;
    for part in &open {
        answers.extend(waiting(part)?);
    }
    section(&mut lines, "Who has to answer", answers);
    if parts.is_empty() {
        lines.push(format!("\nNot split. When it is more than one piece: `harness task fork \"<part>\" --carries D1 --due 2d --no-focus -t {}`", task.id));
    } else {
        section(&mut lines, "Nobody carries", uncarried(task, &parts));
    }
    lines.extend(suggestion(task).map(|line| format!("\n{line}")));
    Ok(lines.join("\n"))
}

/// Every open task that is late or waits for an answer; the ones that are fine are only counted.
pub fn all_risks() -> Result<String> {
    let all = tasks::all_tasks()?;
    let open: Vec<&Task> = all.iter().filter(|task| is_open(task)).collect();
    let mut lines = vec!["# What needs you".to_string()];
    let (mut risky, mut answers, mut fine) = (Vec::new(), Vec::new(), 0);
    for task in &open {
        let parent = task.parent.as_ref().and_then(|id| all.iter().find(|other| other.id == *id && !task.carries.is_empty()));
        let (late, wait) = (risks(task, parent, &all), waiting(task)?);
        fine += usize::from(late.is_empty() && wait.is_empty());
        risky.extend(late);
        answers.extend(wait);
    }
    section(&mut lines, "At risk", risky);
    section(&mut lines, "Who has to answer", answers);
    lines.push(format!("\n{fine} other open task(s): nothing to say about them."));
    Ok(lines.join("\n"))
}

/// The layer the change itself points to, and why. None when it says nothing.
fn seen(task: &Task, files: &[String], owners: &crate::config::OwnersConfig, repositories: &[String], others: &[Task]) -> Option<(&'static str, String)> {
    let touched: BTreeSet<&str> = files.iter().flat_map(|path| tasks::owners_of(owners, path)).collect();
    if touched.len() > 1 {
        return Some(("cross_org", format!("it changes what {} own", touched.into_iter().collect::<Vec<_>>().join(" and "))));
    }
    if let Some(why) = fundamentals::contract_in(files) {
        return Some(("system", why));
    }
    let inside = |repo: &String, path: &String| path.starts_with(&format!("{repo}/"));
    let changed = repositories.iter().filter(|repo| match repo.as_str() {
        "" => files.iter().any(|path| !repositories.iter().any(|other| !other.is_empty() && inside(other, path))),
        repo => files.iter().any(|path| path.starts_with(&format!("{repo}/"))),
    }).count();
    if changed > 1 {
        return Some(("system", format!("it changes {changed} repositories")));
    }
    let parts = parts(task, others).len();
    if parts > 1 {
        return Some(("system", format!("it is split into {parts} parts")));
    }
    fundamentals::structure_in(files).map(|why| ("module", why))
}

/// One line that proposes a layer, when nobody stated one and the change points above a single task.
pub fn suggestion(task: &Task) -> Option<String> {
    if !task.layer.is_empty() || !is_open(task) {
        return None;
    }
    let root = PathBuf::from(&task.root);
    let files = tasks::changed_files(&root, task).ok().flatten().unwrap_or_default();
    let owners = crate::paths::Project::new(&root).config().ok()?.owners.clone();
    let repositories: Vec<String> = tasks::baselines(&root).into_iter().map(|one| one.path).collect();
    let (layer, why) = seen(task, &files, &owners, &repositories, &tasks::all_tasks().ok()?)
        .or_else(|| fundamentals::large(task, &files).map(|why| ("module", why)))?;
    let above = if position::above(layer) {
        format!(" That is above what you own ({}): bring in who does.", layer_code(&position::owns()))
    } else {
        String::new()
    };
    let added = fundamentals::added_at(layer);
    Some(format!(
        "This looks like {} (`{layer}`): {why}.{above} If the human agrees: `harness task edit --layer {layer} -t {}` (it then also asks: {added}).",
        layer_code(layer), task.id
    ))
}

/// Refuse to take a stated layer down without the human: it would drop what that layer asks for.
pub fn may_lower(task: &Task, layer: &str, by: &str) -> Result<()> {
    if by.is_empty() && !task.layer.is_empty() && layer_rank(layer) < layer_rank(&task.layer) {
        bail!(
            "{} is at {}: a lower layer asks for less, which is the human's word: name the message in which they said it (--from M-n)",
            task.id, layer_code(&task.layer)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::path::Path;

    fn new(root: &Path, title: &str, due: &str, dod: &[&str]) -> Task {
        tasks::create(root, Some(root), title, "", due, None, true, dod, &[], &[], Some(false)).unwrap()
    }

    #[test]
    fn a_split_task_names_what_nobody_carries_what_decides_the_date_and_who_must_answer() {
        let mut home = Home::new("breakdown-");
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let mut whole = new(&repo, "Partial refund", "4d", &["buyers can refund a part", "finance sees it", "the page explains it"]);
        whole.layer = "system".into();
        tasks::save(&mut whole).unwrap();
        assert!(verdict(&whole, &tasks::all_tasks().unwrap()).is_none(), "nobody split it");
        assert!(plan(&whole).unwrap().contains("Not split."));
        assert!(known_items(&whole, &["D9".into()]).is_err());

        let mut part = |title: &str, due: &str, carries: &str| {
            let mut child = tasks::fork(&mut whole, title, "", due, None, true, &["a", "b"], &[], Some(false)).unwrap();
            let items = known_items(&whole, &[carries.to_lowercase()]).unwrap();
            carry(&mut child, &whole, &items).unwrap();
            child
        };
        let mut server = part("The refund service", "2d", "D1");
        let mut ledger = part("The ledger export", "1d", "D2");
        assert_eq!(server.layer, "", "a part owes what its own change calls for");
        assert!(need(&mut ledger, &server, false).unwrap().unwrap().contains("not before"), "due before what it waits for");
        assert!(need(&mut server, &ledger, false).is_err(), "neither could start");
        assert!(need(&mut server.clone(), &server, false).is_err());
        asks::question(&whole.id, "Do discounts refund pro rata?", "Li Si", "", "", None, "pro rata").unwrap();

        let page = plan(&whole).unwrap();
        for said in [
            "carries D2; after The refund service [queued]", "## What decides the date\n- The refund service → The ledger export",
            "## Nobody carries\n- D3 the page explains it", "Do discounts refund pro rata? (Li Si; meanwhile: pro rata",
        ] {
            assert!(page.contains(said), "{}\n{}", said, page);
        }
        let (pass, detail) = verdict(&whole, &tasks::all_tasks().unwrap()).unwrap();
        assert!(!pass && detail.contains("nobody carries D3") && detail.contains("The ledger export"), "{}", detail);

        // Two days later one part is late and says nothing; a quiet task is only counted.
        new(&repo, "Quiet", "30d", &["x"]);
        home.set_more("HARNESS_NOW", "2026-03-03T08:00:00Z");
        let page = all_risks().unwrap();
        assert!(page.contains("The ledger export") && page.contains("is 23h late") && page.contains("none of its 2 items is settled"), "{}", page);
        assert!(!page.contains("Quiet") && page.contains("1 other open task"), "{}", page);

        assert!(need(&mut ledger, &server, true).unwrap().is_none() && ledger.needs.is_empty());
        for id in [&server.id, &ledger.id] {
            tasks::close(&repo, &mut tasks::load(id).unwrap(), "shipped", &[]).unwrap();
        }
        let mut whole = tasks::load(&whole.id).unwrap();
        whole.dod[2].status = "attested".into();
        assert!(verdict(&whole, &tasks::all_tasks().unwrap()).unwrap().0);
    }

    #[test]
    fn a_layer_is_proposed_by_what_changed_and_only_the_human_takes_one_down() {
        let home = Home::new("breakdown-layer-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let task = new(&repo, "t", "", &["x"]);
        let owners: crate::config::OwnersConfig = serde_json::from_value(serde_json::json!({
            "area": [{"path": ["pay/**"], "owner": "payments"}, {"path": ["web/**"], "owner": "web"}]
        })).unwrap();
        let at = |files: &[&str], repositories: &[&str]| {
            let own = |list: &[&str]| list.iter().map(|one| one.to_string()).collect::<Vec<_>>();
            seen(&task, &own(files), &owners, &own(repositories), &[]).map_or("", |(layer, _)| layer)
        };
        assert_eq!(at(&["pay/a.go", "web/b.ts"], &[""]), "cross_org");
        assert_eq!(at(&["api/openapi.yaml"], &[""]), "system");
        assert_eq!(at(&["one/a.go", "two/b.go"], &["", "one", "two"]), "system");
        assert_eq!(at(&["db/migrations/1.sql"], &[""]), "module");
        for quiet in [&["pay/a.go", "pay/b.go"][..], &["web/button.tsx"], &["README.md"], &[]] {
            assert_eq!(at(quiet, &["", "one"]), "", "{:?}", quiet);
        }
        std::fs::create_dir_all(repo.join("db/migrations")).unwrap();
        std::fs::write(repo.join("db/migrations/1.sql"), "x").unwrap();
        assert!(suggestion(&task).unwrap().starts_with("This looks like P6"));
        let stated = Task { layer: "system".into(), ..task.clone() };
        assert!(suggestion(&stated).is_none(), "somebody said what it is");
        assert!(may_lower(&stated, "task", "").is_err() && may_lower(&stated, "", "").is_err());
        assert!(may_lower(&stated, "task", "M-1").is_ok() && may_lower(&stated, "platform", "").is_ok() && may_lower(&task, "task", "").is_ok());
    }
}
