//! Goal-only intake: restate, pick a playbook, draft a Definition of Done.
//!
//! The human (or front desk) states three things — goal, what done means, what evidence a real run
//! must show — and harness drafts the task. Confirmation calls [`commit`], which creates the task
//! the same way `harness task new` does. Matching a playbook is keyword routing, not a model call.
use std::path::Path;

use crate::bail;
use crate::data;
use crate::tasks::{self, Task};
use crate::util::{self, Result};

/// A drafted task waiting for the human's yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub goal: String,
    pub restatement: String,
    pub ambiguity: String,
    pub playbook: String,
    pub playbook_why: String,
    pub dod: Vec<String>,
    pub checks: Vec<String>,
    pub skips: Vec<String>,
    pub due: String,
}

/// Build a draft from the three intake fields. Does not write anything.
pub fn draft(goal: &str, done: &str, evidence: &str, due: &str) -> Result<Draft> {
    let goal = util::one_line(goal, 240);
    let done = util::one_line(done, 240);
    let evidence = util::one_line(evidence, 240);
    if goal.is_empty() {
        bail!("intake needs a goal");
    }
    if done.is_empty() {
        bail!("intake needs --done: what must be true when the task closes");
    }
    if evidence.is_empty() {
        bail!("intake needs --evidence: what a real run must show");
    }
    let (playbook, playbook_why) = match_playbook(&goal, &done);
    let title = title_from(&goal);
    let mut dod = vec![done.clone()];
    let mut checks = Vec::new();
    let mut skips = Vec::new();
    // Evidence becomes a check when it looks like a command; otherwise an attestation item.
    if looks_like_command(&evidence) {
        checks.push(format!("{} :: {}", done, evidence));
        dod.clear();
    } else {
        dod.push(format!("Evidence on record: {}", evidence));
        skips.push(format!(
            "skip: no command in --evidence ({evidence:?}); agent must `harness prove` before done"
        ));
    }
    if playbook == "timeline-rca" {
        dod.push("Timeline built before the cause is named".to_string());
    }
    if playbook == "test-report" {
        dod.push(
            "Report quality: run harness report test guide with the scenario, validate the candidate and retain the delivery receipt and handoff evidence"
                .to_string(),
        );
    }
    if playbook == "testing" {
        skips
            .push("skip: full test ladder — only the rung named in --done is required".to_string());
    }
    if crate::formal::suggested(&format!("{goal} {done}")) {
        skips.push(
            "consider: `harness formal init <name>` — goal language suggests concurrency/retry"
                .to_string(),
        );
    }
    let restatement =
        format!("You want: {goal}. Done means: {done}. A real run must show: {evidence}.");
    let ambiguity = guess_ambiguity(&goal, &done);
    Ok(Draft {
        title,
        goal,
        restatement,
        ambiguity,
        playbook,
        playbook_why,
        dod,
        checks,
        skips,
        due: due.trim().to_string(),
    })
}

/// Render the draft for the human to confirm or correct.
pub fn render(draft: &Draft) -> String {
    let mut lines = vec![
        format!("Intake draft: {}", draft.title),
        draft.restatement.clone(),
        format!("Ambiguity to confirm: {}", draft.ambiguity),
        format!("Playbook: {} — {}", draft.playbook, draft.playbook_why),
        "Definition of Done:".to_string(),
    ];
    for item in &draft.dod {
        lines.push(format!("  - {item}"));
    }
    for check in &draft.checks {
        lines.push(format!("  - check: {check}"));
    }
    for skip in &draft.skips {
        lines.push(format!("  - {skip}"));
    }
    if !draft.due.is_empty() {
        lines.push(format!("Due: {}", draft.due));
    }
    lines.push("Confirm with `harness intake commit` (or recreate after edits).".to_string());
    lines.join("\n")
}

/// Create the task from a confirmed draft.
pub fn commit(cwd: &Path, root: Option<&Path>, draft: &Draft, focus: Option<bool>) -> Result<Task> {
    let dod: Vec<&str> = draft.dod.iter().map(String::as_str).collect();
    let checks: Vec<&str> = draft.checks.iter().map(String::as_str).collect();
    tasks::create(
        cwd,
        root,
        &draft.title,
        &draft.goal,
        &draft.due,
        None,
        true,
        &dod,
        &checks,
        &[],
        focus,
    )
}

fn title_from(goal: &str) -> String {
    let trimmed = goal.trim();
    if trimmed.chars().count() <= 72 {
        return trimmed.to_string();
    }
    let mut out = String::new();
    for (index, ch) in trimmed.chars().enumerate() {
        if index >= 69 {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

fn looks_like_command(text: &str) -> bool {
    let text = text.trim();
    text.starts_with("make ")
        || text.starts_with("cargo ")
        || text.starts_with("npm ")
        || text.starts_with("pnpm ")
        || text.starts_with("pytest")
        || text.starts_with("go test")
        || text.starts_with("harness ")
        || text.contains(" && ")
}

fn match_playbook(goal: &str, done: &str) -> (String, String) {
    let hay = format!("{goal} {done}").to_lowercase();
    // Match whole English words so "latest report" cannot trigger a new acceptance item.
    if [goal, done].iter().any(|field| {
        let words = field.to_ascii_lowercase();
        let tokens: Vec<_> = words
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        field.contains("测试报告")
            || field.contains("测试准出")
            || tokens
                .windows(2)
                .any(|pair| matches!(pair, ["test", "report" | "reports"]))
    }) {
        return (
            "test-report".into(),
            "review release advice and defect handoff separately from test results".into(),
        );
    }
    // First match wins — put the most specific intents first.
    let rules: &[(&str, &[&str], &str)] = &[
        (
            "timeline-rca",
            &[
                "incident",
                "regression",
                "root cause",
                "rca",
                "outage",
                "flaky",
            ],
            "the ask is why something broke",
        ),
        (
            "takeover",
            &[
                "take over",
                "takeover",
                "hand over",
                "handover",
                "onboard",
                "接手",
                "交接",
            ],
            "the ask is to take on a system or bring somebody into it",
        ),
        (
            "testing",
            &["test plan", "coverage", "flake", "assert"],
            "the ask centres on tests",
        ),
        (
            "technical-architecture",
            &[
                "new table",
                "new column",
                "new endpoint",
                "schema",
                "migrate",
            ],
            "the ask places a lasting structure",
        ),
        (
            "coding",
            &["fix", "bug", "implement", "add ", "retry", "refactor"],
            "the ask is to change code",
        ),
        (
            "call-chain",
            &[
                "timeout",
                "dependency",
                "latency",
                "downstream",
                "request path",
            ],
            "the ask touches a request path or dependency",
        ),
        (
            "leadership",
            &[
                "strategy",
                "okr",
                "cross-team",
                "cross_org",
                "delegate",
                "align",
                "roadmap",
                "ownership",
            ],
            "the ask sets direction, aligns owners, or delegates across seats",
        ),
    ];
    for (name, needles, why) in rules {
        if needles.iter().any(|needle| hay.contains(needle)) {
            // Prefer a playbook that actually ships.
            if data::lookup(data::PLAYBOOKS, name).is_some() {
                return ((*name).to_string(), (*why).to_string());
            }
        }
    }
    (
        "definition-of-done".to_string(),
        "default when no stronger playbook matches".to_string(),
    )
}

fn guess_ambiguity(goal: &str, done: &str) -> String {
    let goal_l = goal.to_lowercase();
    let done_l = done.to_lowercase();
    if goal_l.contains("and") || goal_l.contains("，") || goal_l.contains("以及") {
        return "the goal may be two jobs joined by 'and' — confirm the smaller first slice"
            .to_string();
    }
    if done_l.contains("works") || done_l.contains("好了") || done_l.contains("完成") {
        return "done says 'works/完成' without a checkable signal — confirm the real run that proves it"
            .to_string();
    }
    "whether the smallest change that meets --done is enough, or the wider cleanup is in scope"
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::fs;

    #[test]
    fn test_report_quality_survives_a_green_command() {
        let home = Home::new("report-intake-");
        for goal in ["Write regression test report", "编写测试报告并交接"] {
            let d = draft(goal, "refund checks", "make verify", "2h").unwrap();
            assert_eq!(d.playbook, "test-report");
            assert_eq!(d.checks.len(), 1);
            assert!(d.skips.is_empty());
            let task = commit(home.dir.path(), None, &d, Some(false)).unwrap();
            assert!(task.dod.iter().any(|item| {
                item.text.contains("Report quality")
                    && item.check.is_empty()
                    && item.status == "open"
            }));
        }
        let other = draft("Read latest report", "summary", "make verify", "").unwrap();
        assert!(other.dod.is_empty());
        let d = draft("Create test plan", "coverage", "make verify", "").unwrap();
        assert_eq!(d.playbook, "testing");
        assert!(d.dod.is_empty());
    }

    #[test]
    fn drafts_a_command_check_for_make_evidence() {
        let draft = draft(
            "Add retry to the payment client",
            "Retry tests pass",
            "make test-retry",
            "3h",
        )
        .unwrap();
        assert_eq!(draft.playbook, "coding");
        assert!(draft.checks.iter().any(|c| c.contains("make test-retry")));
        assert!(draft.dod.is_empty());
        let text = render(&draft);
        assert!(text.contains("Playbook: coding"));
    }

    #[test]
    fn attestation_when_evidence_is_prose() {
        let draft = draft(
            "Investigate the empty options incident",
            "Root cause proven on a timeline",
            "before/after log excerpts cited",
            "",
        )
        .unwrap();
        assert_eq!(draft.playbook, "timeline-rca");
        assert!(draft.checks.is_empty());
        assert!(draft.dod.iter().any(|d| d.contains("Evidence on record")));
        assert!(draft.skips.iter().any(|s| s.starts_with("skip:")));
    }

    #[test]
    fn commit_creates_a_task() {
        let home = Home::new("intake-");
        let work = home.dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let draft = draft("Add retry", "Retry tests pass", "make test-retry", "2h").unwrap();
        let task = commit(&work, None, &draft, Some(true)).unwrap();
        assert!(task.id.starts_with("T-"));
        assert_eq!(task.state, "active");
    }

    #[test]
    fn missing_fields_fail() {
        assert!(draft("", "x", "y", "").is_err());
        assert!(draft("g", "", "y", "").is_err());
        assert!(draft("g", "d", "", "").is_err());
    }
}
