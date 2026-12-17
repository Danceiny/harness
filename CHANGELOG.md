# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0]

The first release: the engineer kernel.

### Added

- **Engineer and project.** `harness setup` creates an engineer (identity, policy, memory) in its own home;
  `harness init` adopts a repository and finds its verification command.
- **Tasks with a Definition of Done.** Priority by urgent × important, deadlines, a queue with one task in
  hand; generic items, project items and task items decided by commands, attestations or waivers; results
  cached against the working tree; `harness done` closes only when everything passes and records the commit
  and the evidence.
- **The stop gate.** With hooks installed, ending a turn with open items is refused; repeated stops without
  progress end in `stalled` and a notification.
- **Authorization.** Six scenarios for what cannot be undone, twenty-one built-in tripwires, requests the
  human answers in the chat or a terminal, standing grants after three approvals in a row, a policy file to
  tune all of it, and `harness auth withdraw` for a question that is no longer needed.
- **Evidence.** `harness verify` and `harness prove` record command, output, exit code and commit; kept at
  least 90 days.
- **The clock.** Time modes (blitz, sprint, standard, deep) that change parallelism, depth of verification
  and how long to wait for an approval; the time on every message.
- **Handoff.** A per-task document committed with the code, with a portability check.
- **Front desk.** Every message from the human is logged and triaged.
- **Model tiers.** Roles mapped to tiers mapped to any agent CLI and model; `harness delegate` for work
  orders; `harness drive` to hold a headless agent on a task.
- **Memory and lessons.** Long memory per engineer; a lesson that recurs becomes a check.
- **Leases and reclamation.** `harness lease` and `harness gc`.
- **Reports.** Conclusion-first skeletons for eight audiences, and a lint.
- **Method.** Fifteen playbooks and six templates.
- **Integrations.** Claude Code (hooks, skill, plugin), Codex CLI, ZCode, Qoder, MiniMax Code, dsh and any
  `AGENTS.md` reader; bridges to LoopX and OpenViking; coexistence with Orca and CC Switch; a Key channel.
- **One-command install** and uninstall (`install.sh`), and `harness doctor`.

[Unreleased]: https://github.com/Danceiny/harness/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/Danceiny/harness/releases/tag/v0.1.0
