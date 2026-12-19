//! Universal harness data compiled into the binary: policy, contract, skill, playbooks, templates.
//!
//! **Non-universal** org skill bodies live in org pack git (managed by harness, not this repo).
//! See `docs/data-organization.md`. Paths under `src/harness/data/` change here only.

pub const POLICY_DEFAULT: &str = include_str!("../../src/harness/data/policy.default.toml");
pub const CONTRACT: &str = include_str!("../../src/harness/data/contract.md");
pub const SKILL: &str = include_str!("../../src/harness/data/skill/SKILL.md");

/// Playbooks by file name: `priority.md`, `call-chain.md`, …
pub const PLAYBOOKS: &[(&str, &str)] = &[
    (
        "authorization.md",
        include_str!("../../src/harness/data/playbooks/authorization.md"),
    ),
    (
        "business-architecture.md",
        include_str!("../../src/harness/data/playbooks/business-architecture.md"),
    ),
    (
        "call-chain.md",
        include_str!("../../src/harness/data/playbooks/call-chain.md"),
    ),
    (
        "coding.md",
        include_str!("../../src/harness/data/playbooks/coding.md"),
    ),
    (
        "definition-of-done.md",
        include_str!("../../src/harness/data/playbooks/definition-of-done.md"),
    ),
    (
        "environment.md",
        include_str!("../../src/harness/data/playbooks/environment.md"),
    ),
    (
        "expression.md",
        include_str!("../../src/harness/data/playbooks/expression.md"),
    ),
    (
        "long-term.md",
        include_str!("../../src/harness/data/playbooks/long-term.md"),
    ),
    (
        "priority.md",
        include_str!("../../src/harness/data/playbooks/priority.md"),
    ),
    (
        "super-agent.md",
        include_str!("../../src/harness/data/playbooks/super-agent.md"),
    ),
    (
        "technical-architecture.md",
        include_str!("../../src/harness/data/playbooks/technical-architecture.md"),
    ),
    (
        "testing.md",
        include_str!("../../src/harness/data/playbooks/testing.md"),
    ),
    (
        "time-sense.md",
        include_str!("../../src/harness/data/playbooks/time-sense.md"),
    ),
    (
        "timeline-rca.md",
        include_str!("../../src/harness/data/playbooks/timeline-rca.md"),
    ),
    (
        "token-efficiency.md",
        include_str!("../../src/harness/data/playbooks/token-efficiency.md"),
    ),
];

/// Document templates by name: `adr`, `design`, `rca`, `status`, `task-brief`, `test-plan`,
/// `pack-repo`, `pack-domain`, `pack-stack` (org pack scaffolding — not shipped as org content).
pub const TEMPLATES: &[(&str, &str)] = &[
    (
        "adr",
        include_str!("../../src/harness/data/templates/adr.md"),
    ),
    (
        "design",
        include_str!("../../src/harness/data/templates/design.md"),
    ),
    (
        "rca",
        include_str!("../../src/harness/data/templates/rca.md"),
    ),
    (
        "status",
        include_str!("../../src/harness/data/templates/status.md"),
    ),
    (
        "task-brief",
        include_str!("../../src/harness/data/templates/task-brief.md"),
    ),
    (
        "test-plan",
        include_str!("../../src/harness/data/templates/test-plan.md"),
    ),
    (
        "pack-repo",
        include_str!("../../src/harness/data/templates/pack-repo.md"),
    ),
    (
        "pack-domain",
        include_str!("../../src/harness/data/templates/pack-domain.md"),
    ),
    (
        "pack-stack",
        include_str!("../../src/harness/data/templates/pack-stack.md"),
    ),
    (
        "task-recall-bridge",
        include_str!("../../src/harness/data/templates/task-recall-bridge.md"),
    ),
];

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
