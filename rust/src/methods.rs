//! An engineer's own playbooks: how they do a kind of work, beside the ones harness ships, and passed on to
//! others once the human says so.
//!
//! A method is only as good as the work it was used on, so it goes over with a task it closed. Over there it
//! shows whether anybody opens it: a page nobody reads changes nothing.
use std::path::{Path, PathBuf};

mod catalog;
mod library;
pub(crate) use library::{context, project_context, run, suggest};

use serde_json::Value;

use crate::bail;
use crate::data;
use crate::exchange::{self, Given, Kind};
use crate::journal;
use crate::machine;
use crate::paths::{self, Project};
use crate::share::{self, others, receivers};
use crate::tasks;
use crate::util::{self, HarnessError, Result};

/// Where an engineer's own playbooks are, in their home.
pub const DIR: &str = "playbooks";
/// A playbook is loaded whole into a session, so it is a page. The longest that ships is half of this.
pub(crate) const LONGEST: usize = 12_000;
const OPENED: &str = "playbook.open";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub name: String,
    pub title: String,
    /// The work it is for. The list shows it, and that is how it is found.
    pub when: String,
    /// `<engineer>/<name>` when somebody passed it on, and the day it came.
    pub from: String,
    pub since: String,
    pub text: String,
}

impl Page {
    /// Who passed it on; empty for one of the engineer's own.
    pub fn giver(&self) -> &str {
        self.from
            .split_once('/')
            .map(|(engineer, _)| engineer)
            .unwrap_or("")
    }

    fn same(&self, other: &Page) -> bool {
        self.title == other.title && self.when == other.when && self.text == other.text
    }
}

fn file(home: &Path, name: &str) -> PathBuf {
    home.join(DIR)
        .join(format!("{}.md", util::slugify(name, 60)))
}

fn read(name: &str, text: &str) -> Page {
    let (meta, body) = data::front_matter(text);
    let word = |key: &str| meta.get(key).cloned().unwrap_or_default();
    Page {
        name: name.to_string(),
        title: word("title"),
        when: word("load_when"),
        from: word("from"),
        since: word("since"),
        text: body.trim().to_string(),
    }
}

/// The playbooks one engineer's home holds, by name, read-only.
pub fn pages_in(home: &Path) -> Vec<Page> {
    let entries = std::fs::read_dir(home.join(DIR))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    let mut files: Vec<PathBuf> = entries
        .filter(|path| path.extension().is_some_and(|end| end == "md"))
        .collect();
    files.sort();
    let page = |path: &PathBuf| {
        Some(read(
            path.file_stem()?.to_str()?,
            &std::fs::read_to_string(path).ok()?,
        ))
    };
    files.iter().filter_map(page).collect()
}

pub(crate) fn write(home: &Path, page: &Page) -> Result<()> {
    let mut head = String::new();
    for (key, value) in [
        ("title", &page.title),
        ("load_when", &page.when),
        ("from", &page.from),
        ("since", &page.since),
    ] {
        if !value.is_empty() {
            head.push_str(&format!("{key}: {}\n", util::one_line(value, 400)));
        }
    }
    util::atomic_write(
        &file(home, &page.name),
        &format!("---\n{head}---\n{}\n", page.text),
        util::PRIVATE_MODE,
    )
}

fn mine(name: &str) -> Result<Page> {
    let found = pages_in(&paths::home())
        .into_iter()
        .find(|page| page.name == name);
    found.ok_or_else(|| {
        HarnessError::new(format!(
            "no playbook of your own named {name} (see `harness playbook`)"
        ))
    })
}

/// The names harness ships.
pub(crate) fn shipped() -> impl Iterator<Item = String> {
    data::PLAYBOOKS
        .iter()
        .map(|(file, _)| file.trim_end_matches(".md").to_string())
}

fn given(page: &Page) -> Given {
    Given {
        kind: Kind::Playbook,
        name: page.name.clone(),
        text: page.text.clone(),
        title: page.title.clone(),
        when: page.when.clone(),
        ..Default::default()
    }
}

/// How often a page was opened since it came, by the journal's lines.
pub(crate) fn opens(lines: &[Value], name: &str, since: &str) -> usize {
    let word = |line: &Value, key: &str| {
        line.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    lines
        .iter()
        .filter(|line| {
            word(line, "kind") == OPENED
                && word(line, "playbook") == name
                && word(line, "ts").as_str() >= since
        })
        .count()
}

pub(crate) fn read_there(times: usize) -> String {
    if times == 0 {
        "not opened yet".to_string()
    } else {
        format!("opened {times} time(s)")
    }
}

/// Keep a page as the engineer's own playbook. The title and when to load it come from the page's front
/// matter, unless they are given.
pub fn add(name: &str, text: &str, title: &str, when: &str) -> Result<Page> {
    let slug = util::slugify(name, 60);
    if shipped().any(|name| name == slug) {
        bail!("harness ships a playbook {slug}: give yours another name");
    }
    let mut page = Page {
        from: String::new(),
        since: String::new(),
        ..read(&slug, text)
    };
    for (given, kept) in [(title, &mut page.title), (when, &mut page.when)] {
        if !given.is_empty() {
            *kept = given.to_string();
        }
        *kept = util::one_line(kept, 400);
    }
    if page.title.is_empty() || page.when.is_empty() || page.text.is_empty() {
        bail!("a playbook needs a title (--title), the work it is for (--when) and the method itself: without them nobody finds it");
    }
    let long = page.text.chars().count();
    if long > LONGEST {
        bail!("{long} characters: a playbook is loaded whole, so keep it to one page of at most {LONGEST}");
    }
    write(&paths::home(), &page)?;
    Ok(page)
}

pub fn remove(name: &str) -> Result<()> {
    std::fs::remove_file(file(&paths::home(), &mine(name)?.name))?;
    Ok(())
}

/// Somebody opened one of their own pages, or one that was passed on.
pub fn opened(project: Option<&Project>, name: &str) {
    journal::log(OPENED, project, vec![("playbook", Value::from(name))]);
}

/// My page as another home holds it. Written anew over there it is theirs, and no longer found here.
fn copied(home: &Path, me: &str, name: &str) -> Option<Page> {
    let from = format!("{me}/{name}");
    pages_in(home).into_iter().find(|page| page.from == from)
}

/// Pass a playbook on, or bring the copies up to date with it. `by` is the human's word, as for a lesson.
pub fn share(name: &str, to: &str, task: &str, by: &str) -> Result<Vec<String>> {
    let page = mine(name)?;
    if !page.from.is_empty() {
        bail!("{name} came from {}: whoever wrote it passes it on, so that it can be taken back in one place", page.giver());
    }
    let (homes, there) = receivers(to)?;
    let used = tasks::closed_with(task, "A method")?;
    if by.is_empty() {
        let names: Vec<String> = homes
            .iter()
            .map(|(name, _)| name.clone())
            .chain(there.iter().map(|id| format!("@{id}")))
            .collect();
        return Err(HarnessError::refused(format!(
            "passing a playbook on is the human's to say. Show them this and the page itself (`harness playbook {name}`), \
             then name their message (--from M-n):\n  {name}: {}\n  for: {}\n  {} lines, to {}\n  used on {}{}",
            page.title,
            page.when,
            page.text.lines().count(),
            names.join(", "),
            used.named(),
            exchange::leaves(&there)
        )));
    }
    let me = machine::current()?;
    let mut said = Vec::new();
    for (engineer, home) in &homes {
        let _guard = util::locked(&home.join(DIR), util::LOCK_TIMEOUT)?;
        let held = copied(home, &me, name);
        if held.as_ref().is_some_and(|held| held.same(&page)) {
            said.push(format!("{engineer} has it already."));
            continue;
        }
        let theirs: Vec<String> = pages_in(home).into_iter().map(|page| page.name).collect();
        let (as_name, since) = match &held {
            Some(held) => (held.name.clone(), held.since.clone()),
            None => (share::free_name(&me, name, &theirs), util::iso(util::now())),
        };
        write(
            home,
            &Page {
                name: as_name.clone(),
                from: format!("{me}/{name}"),
                since,
                ..page.clone()
            },
        )?;
        let what = if held.is_some() {
            "is up to date with"
        } else {
            "has it as"
        };
        said.push(format!("{engineer} {what} {as_name}."));
        share::note("playbook.share", name, engineer, by);
    }
    said.extend(exchange::give(Given {
        to: there,
        proof: used.id.clone(),
        by: by.to_string(),
        ..given(&page)
    })?);
    said.push(format!("Whether it is read there: `harness playbook shared`. Take it back: `harness playbook withdraw {name}`."));
    Ok(said)
}

/// Take my page back from everybody who holds it as I gave it.
pub fn withdraw(name: &str) -> Result<Vec<String>> {
    let me = machine::current()?;
    let mut said = Vec::new();
    for (engineer, home) in others() {
        if copied(&home, &me, name).is_none() {
            continue;
        }
        let _guard = util::locked(&home.join(DIR), util::LOCK_TIMEOUT)?;
        let Some(held) = copied(&home, &me, name) else {
            continue;
        };
        std::fs::remove_file(file(&home, &held.name))?;
        said.push(format!("Taken back from {engineer} ({}).", held.name));
        share::note("playbook.withdraw", name, &engineer, "");
    }
    said.extend(exchange::take_back(Kind::Playbook, name)?);
    if said.is_empty() {
        bail!("nobody here holds {name} from {me}");
    }
    Ok(said)
}

/// Each playbook I passed on, who holds it, how often it was opened there and whether it is still mine.
pub fn shared() -> Result<String> {
    let me = machine::current()?;
    let own = pages_in(&paths::home());
    let mut rows = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (engineer, home) in others() {
        let held: Vec<Page> = pages_in(&home)
            .into_iter()
            .filter(|page| page.giver() == me)
            .collect();
        if held.is_empty() {
            continue;
        }
        let lines = journal::all_in(&home);
        for page in held {
            let name = page
                .from
                .split_once('/')
                .map(|(_, name)| name)
                .unwrap_or("");
            let read = read_there(opens(&lines, &page.name, &page.since));
            let now = match own.iter().find(|mine| mine.name == name) {
                None => format!("; you no longer hold it: `harness playbook withdraw {name}`"),
                Some(mine) if !mine.same(&page) => {
                    format!("; you changed yours since: share it with {engineer} again")
                }
                Some(_) => String::new(),
            };
            let since = page.since.get(..10).unwrap_or("");
            rows.entry(name.to_string()).or_default().push(format!(
                "  {engineer} ({}, since {since}): {read}{now}",
                page.name
            ));
        }
    }
    exchange::merge(
        &mut rows,
        exchange::rows(Kind::Playbook, &|name| {
            own.iter().find(|page| page.name == name).map(given)
        })?,
    );
    if rows.is_empty() {
        return Ok(
            "Nothing passed on yet: `harness playbook share <name> --to <engineer> --task T-…`"
                .to_string(),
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

    use crate::testutil::{engineer_dir, Home};

    const PAGE: &str = "---\ntitle: Moving money\nload_when: refunds, payouts\n---\n# Moving money\n\n1. Write the ledger line first.\n";

    #[test]
    fn a_method_goes_over_with_the_work_it_was_used_on_and_shows_whether_it_is_read() {
        let mut home = Home::new("methods-");
        let machine = home.machine();
        for name in ["ada", "bob", "cy"] {
            let at = engineer_dir(&machine, name);
            std::fs::create_dir_all(at.join("tasks")).unwrap();
            std::fs::write(
                at.join("engineer.toml"),
                format!("[engineer]\nid = \"{name}\"\n"),
            )
            .unwrap();
        }
        for (id, state) in [("T-shop-1", "done"), ("T-shop-2", "active")] {
            let task = tasks::Task {
                id: id.to_string(),
                title: "Refunds".to_string(),
                state: state.to_string(),
                ..Default::default()
            };
            let at = engineer_dir(&machine, "ada").join("tasks").join(id);
            std::fs::create_dir_all(&at).unwrap();
            util::write_json(
                &at.join("task.json"),
                &serde_json::to_value(&task).unwrap(),
                util::DEFAULT_MODE,
            )
            .unwrap();
        }
        home.set_more("HARNESS_ENGINEER", "cy");
        add("money", "Mine.", "My money", "never").unwrap();
        home.set_more("HARNESS_ENGINEER", "ada");
        home.set_more("HARNESS_NOW", "2026-12-25T08:00:00Z");

        let wrong = |name: &str, text: &str| add(name, text, "", "").unwrap_err().message;
        assert!(wrong("Testing", PAGE).contains("harness ships a playbook testing"));
        assert!(wrong("money", "Just do it.").contains("--when"));
        assert!(wrong("money", &format!("{PAGE}{}", "x".repeat(LONGEST))).contains("one page"));
        let page = add("money", PAGE, "", "refunds, payouts, chargebacks").unwrap();
        assert_eq!(
            (page.title.as_str(), page.when.as_str()),
            ("Moving money", "refunds, payouts, chargebacks")
        );

        let refused = |task: &str, by: &str| share("money", "bob", task, by).unwrap_err().message;
        assert!(refused("", "M-1").contains("--task"));
        assert!(refused("T-shop-2", "M-1").contains("is active"));
        let shown = refused("T-shop-1", "");
        assert!(shown.contains("money: Moving money\n  for: refunds, payouts, chargebacks\n  3 lines, to bob\n  used on "), "{shown}");
        let of = |name: &str| pages_in(&engineer_dir(&machine, name));
        assert!(
            of("bob").is_empty(),
            "nothing goes over before the human says so"
        );

        let said = share("money", "all", "T-shop-1", "M-1").unwrap().join("\n");
        assert!(
            said.contains("bob has it as money.") && said.contains("cy has it as ada-1-money."),
            "{said}"
        );
        assert!(
            of("cy")
                .iter()
                .any(|page| page.name == "money" && page.text == "Mine."),
            "never over a page of theirs"
        );
        assert!(shared()
            .unwrap()
            .contains("bob (money, since 2026-12-25): not opened yet"));

        home.set_more("HARNESS_ENGINEER", "bob");
        home.set_more("HARNESS_NOW", "2026-12-26T08:00:00Z");
        opened(None, "money");
        assert!(share("money", "cy", "T-shop-1", "M-1")
            .unwrap_err()
            .message
            .contains("came from ada"));
        home.set_more("HARNESS_ENGINEER", "ada");
        add("money", &PAGE.replace("first", "last"), "", "").unwrap();
        let page = shared().unwrap();
        assert!(
            page.contains(
                "bob (money, since 2026-12-25): opened 1 time(s); you changed yours since"
            ),
            "{page}"
        );
        assert!(share("money", "bob", "T-shop-1", "M-1").unwrap()[0]
            .contains("is up to date with money"));
        assert!(
            of("bob")[0].text.contains("last")
                && shared()
                    .unwrap()
                    .contains("bob (money, since 2026-12-25): opened 1 time(s)\n")
        );

        // Written anew by whoever got it, it is theirs.
        home.set_more("HARNESS_ENGINEER", "bob");
        add("money", "Our way.", "Money", "refunds").unwrap();
        home.set_more("HARNESS_ENGINEER", "ada");
        remove("money").unwrap();
        assert!(shared()
            .unwrap()
            .contains("cy (ada-1-money, since 2026-12-25): not opened yet; you no longer hold it"));
        assert_eq!(
            withdraw("money").unwrap(),
            ["Taken back from cy (ada-1-money)."]
        );
        assert_eq!((of("bob").len(), of("cy").len()), (1, 1));
    }
}
