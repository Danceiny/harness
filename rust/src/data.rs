//! Universal harness data compiled into the binary: policy, contract, skill, playbooks, templates.
//!
//! They are compiled in, so one file is the whole install and nothing can go missing on a machine. They
//! live in `rust/data` (the skill is also mirrored at `skills/harness` for the agent plugin); the paths
//! change in this file and nowhere else.
//! **Non-universal** org skill bodies live in org pack git (managed by harness, not this repo).
//! See `docs/data-organization.md`.

use std::collections::BTreeMap;

pub const POLICY_DEFAULT: &str = include_str!("../data/policy.default.toml");
pub const CONTRACT: &str = include_str!("../data/contract.md");
pub const SKILL: &str = include_str!("../data/skill/SKILL.md");

/// Playbooks by file name: `priority.md`, `call-chain.md`, …
pub const PLAYBOOKS: &[(&str, &str)] = &[
    (
        "authorization.md",
        include_str!("../data/playbooks/authorization.md"),
    ),
    (
        "business-architecture.md",
        include_str!("../data/playbooks/business-architecture.md"),
    ),
    (
        "call-chain.md",
        include_str!("../data/playbooks/call-chain.md"),
    ),
    (
        "coding.md",
        include_str!("../data/playbooks/coding.md"),
    ),
    (
        "comments.md",
        include_str!("../data/playbooks/comments.md"),
    ),
    (
        "context.md",
        include_str!("../data/playbooks/context.md"),
    ),
    (
        "definition-of-done.md",
        include_str!("../data/playbooks/definition-of-done.md"),
    ),
    (
        "formal.md",
        include_str!("../data/playbooks/formal.md"),
    ),
    (
        "environment.md",
        include_str!("../data/playbooks/environment.md"),
    ),
    (
        "estimating.md",
        include_str!("../data/playbooks/estimating.md"),
    ),
    ("planning.md", include_str!("../data/playbooks/planning.md")),
    (
        "expression.md",
        include_str!("../data/playbooks/expression.md"),
    ),
    (
        "judgement.md",
        include_str!("../data/playbooks/judgement.md"),
    ),
    (
        "leadership.md",
        include_str!("../data/playbooks/leadership.md"),
    ),
    (
        "long-term.md",
        include_str!("../data/playbooks/long-term.md"),
    ),
    (
        "priority.md",
        include_str!("../data/playbooks/priority.md"),
    ),
    (
        "review.md",
        include_str!("../data/playbooks/review.md"),
    ),
    (
        "super-agent.md",
        include_str!("../data/playbooks/super-agent.md"),
    ),
    (
        "technical-architecture.md",
        include_str!("../data/playbooks/technical-architecture.md"),
    ),
    (
        "test-report.md",
        include_str!("../data/playbooks/test-report.md"),
    ),
    (
        "testing.md",
        include_str!("../data/playbooks/testing.md"),
    ),
    (
        "time-sense.md",
        include_str!("../data/playbooks/time-sense.md"),
    ),
    (
        "incident.md",
        include_str!("../data/playbooks/incident.md"),
    ),
    (
        "takeover.md",
        include_str!("../data/playbooks/takeover.md"),
    ),
    (
        "timeline-rca.md",
        include_str!("../data/playbooks/timeline-rca.md"),
    ),
    (
        "token-efficiency.md",
        include_str!("../data/playbooks/token-efficiency.md"),
    ),
    (
        "upkeep.md",
        include_str!("../data/playbooks/upkeep.md"),
    ),
    (
        "verifiable-environment.md",
        include_str!("../data/playbooks/verifiable-environment.md"),
    ),
];

/// Document templates by name: `adr`, `design`, `rca`, `status`, `task-brief`, `test-plan`,
/// `pack-repo`, `pack-domain`, `pack-stack` (org pack scaffolding — not shipped as org content).
pub const TEMPLATES: &[(&str, &str)] = &[
    (
        "adr",
        include_str!("../data/templates/adr.md"),
    ),
    (
        "context-brief",
        include_str!("../data/templates/context-brief.md"),
    ),
    (
        "design",
        include_str!("../data/templates/design.md"),
    ),
    (
        "rca",
        include_str!("../data/templates/rca.md"),
    ),
    (
        "status",
        include_str!("../data/templates/status.md"),
    ),
    (
        "task-brief",
        include_str!("../data/templates/task-brief.md"),
    ),
    (
        "test-plan",
        include_str!("../data/templates/test-plan.md"),
    ),
    (
        "test-report",
        include_str!("../data/templates/test-report.md"),
    ),
    (
        "pack-repo",
        include_str!("../data/templates/pack-repo.md"),
    ),
    (
        "pack-domain",
        include_str!("../data/templates/pack-domain.md"),
    ),
    (
        "pack-stack",
        include_str!("../data/templates/pack-stack.md"),
    ),
    (
        "task-recall-bridge",
        include_str!("../data/templates/task-recall-bridge.md"),
    ),
];

/// What stands between `---` lines at the top of a page, and the page without it.
pub fn front_matter(text: &str) -> (BTreeMap<String, String>, String) {
    let mut meta = BTreeMap::new();
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some((head, tail)) = rest.split_once("\n---") {
            for line in head.lines() {
                if let Some((key, value)) = line.split_once(':') {
                    meta.insert(
                        key.trim().to_string(),
                        value
                            .trim()
                            .trim_matches(|c| c == '"' || c == '\'')
                            .to_string(),
                    );
                }
            }
            return (meta, tail.trim_start_matches('\n').to_string());
        }
    }
    (meta, text.to_string())
}

/// A playbook or template by name, without its extension: `harness playbook call-chain`.
pub fn lookup(table: &[(&'static str, &'static str)], name: &str) -> Option<&'static str> {
    let wanted = name.trim_end_matches(".md");
    table
        .iter()
        .find(|(file, _)| file.trim_end_matches(".md") == wanted)
        .map(|(_, text)| *text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_file_is_named_once_and_found_by_name() {
        for (name, text) in PLAYBOOKS {
            assert!(
                text.starts_with("---\nname: "),
                "{} has no front matter",
                name
            );
            assert!(lookup(PLAYBOOKS, name).is_some());
        }
        for (name, text) in TEMPLATES {
            assert!(!text.trim().is_empty(), "{} is empty", name);
            assert!(lookup(TEMPLATES, name).is_some());
        }
        assert!(lookup(PLAYBOOKS, "no-such-page").is_none());
    }
}
