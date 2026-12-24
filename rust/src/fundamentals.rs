//! The basics good teams keep by habit, asked for by name when the work calls for them: how a change
//! is undone, who looks after the release, which teams agreed, what happens after an incident.
//!
//! Each is a generic Definition-of-Done item that appears only where it applies: from a layer upward
//! (`task` P5 … `platform` P9, each keeping the ones below it), on a change that is hard to take back,
//! or on an incident. What can be read from the record is read from it (a task that watches the
//! release, one that owns the root cause); the rest is a section of the handoff. harness sees that the
//! section says something, not that it is right: that is for whoever reviews it.
use std::sync::OnceLock;

use regex::Regex;

use crate::handoff;
use crate::tasks::{layer_code, layer_rank, ItemResult, Task};

/// One of the basics.
pub struct Fundamental {
    pub id: &'static str,
    pub text: &'static str,
    /// The lowest layer it is asked at, whatever changed; empty when only something else asks for it.
    pub from: &'static str,
    /// The handoff section that answers it.
    pub section: &'static str,
    pub asks: &'static str,
}

pub const FUNDAMENTALS: [Fundamental; 9] = [
    Fundamental {
        id: "scope",
        text: "Who it is for, what shows it worked and what is left out are written down",
        from: "module",
        section: crate::requirements::SCOPE,
        asks: "who it is for, the number or observation that shows it worked, and what this does not do",
    },
    Fundamental {
        id: "reproduced",
        text: "The defect was seen failing before it was seen fixed",
        from: "",
        section: "## Reproduction",
        asks: "why it could not be shown failing, and what was seen instead",
    },
    Fundamental {
        id: "rollback",
        text: "How this is undone is written down",
        from: "module",
        section: "## Rollback",
        asks: "the step that undoes it, what tells you to take it, and what it does not undo (data, messages already sent)",
    },
    Fundamental {
        id: "decided",
        text: "The decision is on record with who made it",
        from: "system",
        section: "## Decisions",
        asks: "what was decided, by whom, and the option that lost",
    },
    Fundamental {
        id: "observed",
        text: "Somebody looks at it after release",
        from: "system",
        section: "",
        asks: "`harness task watch \"<the number and what it should be>\" --in 7d` leaves a task that comes due then",
    },
    Fundamental {
        id: "agreed",
        text: "Every team this affects is named, with who decides",
        from: "cross_org",
        section: handoff::OWNER_MAP,
        asks: "one row per team: behavior | owner | consumers | decider | evidence",
    },
    Fundamental {
        id: "adoption",
        text: "Who moves, by when, and what is retired is written down",
        from: "platform",
        section: "## Adoption",
        asks: "who has to move and by when, how they are helped, and what is switched off at the end",
    },
    Fundamental {
        id: "timeline",
        text: "The incident has a timeline and an impact",
        from: "",
        section: "## Timeline",
        asks: "who was affected and how much, then when it started, was noticed, was stopped and was over (UTC, each with its source)",
    },
    Fundamental {
        id: "aftermath",
        text: "What was changed by hand is put back, and the cause has an owner",
        from: "",
        section: "## Temporary changes",
        asks: "each step taken by hand and how it was put back, or `none`",
    },
];

/// Paths whose change outlives a revert of the commit: schemas, pipelines, what runs in production.
fn hard_to_undo(path: &str) -> bool {
    static PATHS: OnceLock<Regex> = OnceLock::new();
    PATHS
        .get_or_init(|| {
            Regex::new(r"(?i)(?:^|/)(?:migrations?|db/migrate|alembic/versions|flyway|liquibase|helm|charts|k8s|kubernetes|terraform)/|\.tf$|\.(?:up|down)\.sql$|(?:^|/)V\d[\w.]*__\w+\.sql$")
                .expect("hard to undo paths")
        })
        .is_match(path)
}

fn is_prose(path: &str) -> bool {
    let name = path.to_lowercase();
    [".md", ".mdx", ".rst", ".adoc", ".txt"].iter().any(|end| name.ends_with(end))
        && !name.ends_with("requirements.txt")
        && !name.ends_with("cmakelists.txt")
}

pub fn is_incident(task: &Task) -> bool {
    task.severity == "incident"
}

/// The title says a defect is fixed, and not one of wording or layout.
fn is_fix(task: &Task) -> bool {
    static FIX: OnceLock<Regex> = OnceLock::new();
    static SMALL: OnceLock<Regex> = OnceLock::new();
    let fix = FIX.get_or_init(|| Regex::new(r"(?i)\b(?:fix(?:es|ed|ing)?|bugs?|bugfix|hotfix|regression|defect)\b|修复|修\s*bug|缺陷|故障").expect("fix titles"));
    let small = SMALL.get_or_init(|| Regex::new(r"(?i)\b(?:typos?|wording|lint|format(?:ting)?|comments?|docs?|spelling|warnings?)\b|错别字|文案|注释|格式|排版").expect("small fix titles"));
    fix.is_match(&task.title) && !small.is_match(&task.title)
}

/// A command of this task that failed and, later, passed.
fn failed_then_passed(task: &Task) -> Option<String> {
    let mut red = std::collections::BTreeSet::new();
    for project in crate::claims::projects(task) {
        for row in crate::evidence::entries(&project, 0, &task.id) {
            let Some(command) = row.get("command").and_then(serde_json::Value::as_str) else { continue };
            let passed = row.get("exit_code").and_then(serde_json::Value::as_i64) == Some(0);
            if passed && red.contains(command) {
                return Some(command.to_string());
            }
            if !passed {
                red.insert(command.to_string());
            }
        }
    }
    None
}

/// Why this basic is asked of this task, or None when it is not.
fn because(known: &Fundamental, task: &Task, changed: &Option<Vec<String>>) -> Option<String> {
    if matches!(known.id, "timeline" | "aftermath") {
        return is_incident(task).then(|| "this is an incident".to_string());
    }
    // Nothing shipped, nothing to take back or look after: a question answered, a decision prepared.
    // Prose alone is decided on and agreed; it is not run, so there is nothing to roll back or watch.
    if let Some(paths) = changed {
        let runs = paths.iter().any(|path| !is_prose(path));
        if paths.is_empty() || (!runs && matches!(known.id, "scope" | "rollback" | "observed" | "adoption")) {
            return None;
        }
    }
    if known.id == "reproduced" {
        let code = changed.as_ref().is_some_and(|paths| paths.iter().any(|path| !is_prose(path)));
        return (code && is_fix(task)).then(|| "this fixes a defect".to_string());
    }
    if layer_rank(&task.layer)? >= layer_rank(known.from)? {
        return Some(format!("asked from {} up", layer_code(known.from)));
    }
    if known.id == "rollback" {
        let path = changed.as_ref()?.iter().find(|path| hard_to_undo(path))?;
        return Some(format!("reverting the commit does not undo {}", path));
    }
    None
}

/// The basics this task owes, each with its verdict.
pub fn results(task: &Task, changed: &Option<Vec<String>>, others: &[Task]) -> Vec<ItemResult> {
    let mut found = Vec::new();
    for known in &FUNDAMENTALS {
        let Some(why) = because(known, task, changed) else { continue };
        let written = !known.section.is_empty() && handoff::section_excerpt(task, known.section).is_some();
        let related = |other: &&Task| other.related.contains(&task.id) && other.state != "cancelled";
        let (pass, detail) = match known.id {
            "reproduced" if !written => match failed_then_passed(task) {
                Some(command) => (true, format!("`{}` failed, then passed", crate::util::one_line(&command, 80))),
                None => (false, format!(
                    "{}: no command failed and then passed. Take the fix out (`git stash`), run the check with `harness prove -- <command>`, put it back and run it again; or add `{}` to the handoff — {}",
                    why, known.section, known.asks
                )),
            },
            // The answer to a question somebody else decides is the decision, with who made it.
            "decided" if !written => match crate::requirements::decided(task) {
                Some(ask) => (true, format!("answered in {}", ask)),
                None => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
            },
            "observed" => match others.iter().filter(related).find(|other| is_watch(other)) {
                Some(watch) => (true, format!("watched by {}", watch.id)),
                None => (false, format!("{}: {}", why, known.asks)),
            },
            "aftermath" => {
                let owner = others.iter().filter(related).find(|other| !is_watch(other));
                match (written, owner) {
                    (true, Some(owner)) => (true, format!("the cause is with {}", owner.id)),
                    (false, _) => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
                    (true, None) => (
                        false,
                        format!(
                            "{}: `harness task new \"Root cause: …\" --no-focus`, then `harness task relate <that task> {}`",
                            why, task.id
                        ),
                    ),
                }
            }
            _ if written => (true, format!("in the handoff, `{}`", known.section)),
            _ => (false, format!("{}: add `{}` to the handoff — {}", why, known.section, known.asks)),
        };
        found.push(ItemResult {
            id: known.id.to_string(),
            text: known.text.to_string(),
            source: "generic".to_string(),
            status: if pass { "pass" } else { "fail" }.to_string(),
            detail,
            ..Default::default()
        });
    }
    found
}

/// The start of the title of a task that looks at a release later.
pub const WATCH: &str = "Watch: ";

fn is_watch(task: &Task) -> bool {
    task.title.starts_with(WATCH)
}

/// What each layer adds, for `harness dod list`.
pub fn by_layer(task: &Task) -> String {
    let rank = layer_rank(&task.layer).unwrap_or(0);
    let mut owed: Vec<&str> = FUNDAMENTALS
        .iter()
        .filter(|known| layer_rank(known.from).is_some_and(|from| !known.from.is_empty() && rank >= from))
        .map(|known| known.id)
        .collect();
    if is_fix(task) {
        owed.push("reproduced");
    }
    if is_incident(task) {
        owed.extend(["timeline", "aftermath"]);
    }
    owed.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks;
    use crate::testutil::Home;

    fn owed(task: &Task, changed: &[&str]) -> Vec<(String, String)> {
        let changed = Some(changed.iter().map(|path| path.to_string()).collect());
        results(task, &changed, &tasks::all_tasks().unwrap())
            .into_iter()
            .map(|item| (item.id, item.status))
            .collect()
    }

    fn write(task: &Task, sections: &str) {
        let path = handoff::path_for(task);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, format!("{}\n{}", text, sections)).unwrap();
    }

    #[test]
    fn each_layer_keeps_the_basics_below_it_and_small_work_owes_none() {
        let _home = Home::new("basics-layer-");
        let dir = crate::util::TempDir::new("basics-layer-").unwrap();
        let mut task = tasks::create(dir.path(), Some(dir.path()), "t", "", "", None, true, &["x"], &[], &[], None).unwrap();
        for (layer, ids) in [
            ("", ""),
            ("task", ""),
            ("module", "scope rollback"),
            ("system", "scope rollback decided observed"),
            ("cross_org", "scope rollback decided observed agreed"),
            ("platform", "scope rollback decided observed agreed adoption"),
        ] {
            task.layer = layer.to_string();
            let ids: Vec<String> = ids.split_whitespace().map(str::to_string).collect();
            let found: Vec<String> = owed(&task, &["src/a.rs"]).into_iter().map(|(id, _)| id).collect();
            assert_eq!(found, ids, "{}", layer);
        }
        assert!(owed(&task, &[]).is_empty(), "work that changed nothing");
        let ids = |paths: &[&str]| owed(&task, paths).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids(&["docs/design.md"]), ["decided", "agreed"], "prose is not rolled back or watched");
        assert_eq!(ids(&["requirements.txt"]).len(), 6, "a dependency list is not prose");
        task.layer = String::new();
        for (path, asked) in [("db/migrations/7_drop.sql", true), ("infra/main.tf", true), ("docs/migration.md", false), ("src/helm.rs", false)] {
            assert_eq!(!owed(&task, &[path]).is_empty(), asked, "{}", path);
        }
    }

    #[test]
    fn a_defect_is_seen_failing_first() {
        let home = Home::new("basics-fix-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let new = |title: &str| tasks::create(&repo, Some(&repo), title, "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        let task = new("Fix the double refund");
        let prove = |command: &str| tasks::prove(&crate::paths::Project::new(&repo), &crate::evidence::CommandSpec::Shell(command.into()), "", &task.id, None, &[]).unwrap();
        assert_eq!(owed(&task, &["src/a.rs"]), [("reproduced".to_string(), "fail".to_string())]);
        prove("test -f fixed");
        std::fs::write(repo.join("fixed"), "").unwrap();
        prove("test -d .");
        assert_eq!(owed(&task, &["src/a.rs"])[0].1, "fail", "another command passing shows nothing");
        prove("test -f fixed");
        assert_eq!(owed(&task, &["src/a.rs"])[0].1, "pass");
        for title in ["Fix a typo in the refund page", "Add refunds", "修复文案错别字"] {
            assert!(owed(&new(title), &["src/a.rs"]).is_empty(), "{}", title);
        }
        assert_eq!(owed(&new("修复重复退款"), &["src/a.rs"]).len(), 1);
        assert!(owed(&new("Fix the guide"), &["guide.md"]).is_empty());
    }

    #[test]
    fn a_basic_is_met_by_what_is_written_or_by_a_task_that_answers() {
        let _home = Home::new("basics-met-");
        let dir = crate::util::TempDir::new("basics-met-").unwrap();
        let new = |title: &str| tasks::create(dir.path(), Some(dir.path()), title, "", "", None, true, &["x"], &[], &[], Some(false)).unwrap();
        let mut task = new("ship refunds");
        task.layer = "system".into();
        tasks::save(&mut task).unwrap();
        let open = |task: &Task| owed(task, &["src/a.rs"]).into_iter().filter(|(_, status)| status == "fail").map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(open(&task), ["scope", "rollback", "decided", "observed"]);
        write(&task, "## Scope\nFor buyers; refunds settle within a day; no exchange orders.\n");
        write(&task, "## Rollback\nFlag `partial_refund` off; refunds already paid stay paid.\n");
        tasks::watch(&task, "refund complaints under 5 a day", "7d").unwrap();
        assert_eq!(open(&task), ["decided"], "the placeholder of a section is not an answer");

        let mut incident = new("refunds fail");
        incident.severity = "incident".into();
        tasks::save(&mut incident).unwrap();
        write(&incident, "## Timeline\n16:02 errors start (metric)\n## Temporary changes\nnone\n");
        tasks::watch(&incident, "errors under 0.1%", "1d").unwrap();
        assert_eq!(open(&incident), ["aftermath"], "a look at the number does not own the cause");
        let mut cause = new("Root cause: refunds fail");
        tasks::relate(&mut cause, &incident.id).unwrap();
        assert!(open(&incident).is_empty());
    }
}
