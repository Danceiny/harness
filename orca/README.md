# Harness for Orca

![Turn AI agents into an engineering team. Three robotic arms assemble one orange cube.](assets/cover.jpg)

Give the team a shared Definition of Done. Put [ByteStyle-inspired principles](../docs/principles.md) and candid review into practice.

- **Escalate exceptions.** Report bad news first. Explain what you tried and recommend a decision.
- **Challenge claims.** Be tough on the claim and respectful to the engineer. Look for a counterexample before accepting a fix.
- **Reuse lessons.** Turn that counterexample into a regression test the next agent can run.

**How many fixes can you confidently accept in half an hour?**

Keep dispatching work and reviewing diffs in Orca. Give your agents a shared definition of done with Harness. The sidebar installs the full CLI on the workspace host and opens it in the current workspace.

Imagine a checkout bug. A customer taps Pay twice. The agent reports a green build. Did the ledger actually record just one charge?

- **Agree on the outcome.** Require one charge for a retry and two for distinct orders. Include concurrent retries if they matter.
- **Check the evidence.** Have the agent record the test command and result with `harness prove`. A passing build alone leaves the payment question open.
- **Keep the decision.** Configure approval rules for sensitive actions such as production deployment. Check the integration level with `harness doctor` before relying on enforcement.
- **Change agents without repeating the brief.** Save a checkpoint. In the same checkout, switch agents and choose **Resume work**. Ask the next agent which cases still need a test. Keep the regression test in the repository for future changes.

Try this on two similar fixes, one with your usual workflow and one with Harness. Count the minutes you spend explaining, checking and chasing corrections, including setup. Did you accept more work in the same time without missing a regression? This is a trial you can run. The plugin does not measure your time or decide whether to merge.

## Install and start

1. In Orca 1.4.247+ install **Harness** by Danceiny from Community Plugins once listed. For a local checkout run `orca plugin install .` at the repository root. Review the trusted worker, workspace read and terminal access request.
2. Open **Harness** in a trusted macOS or Linux workspace with a POSIX shell. Choose **Install full release** (curl, tar and SHA-256 tools) or **Build from source** (Git and Rust 1.85+). Both use the plugin's release tag. Check the host before confirming, including on SSH. If already installed, use **Check installation**.
3. Watch the new Harness terminal for the actual result. Setup installs the command, creates an engineer and wires detected agent tools for this OS user across projects. Add `~/.local/bin` to PATH, restart agents and review Codex hooks with `/hooks`.
4. Choose **Initialize project** once per workspace root and review the generated files. **Open full CLI** shows all commands. **Resume work** opens the task brief.

Try the [one-minute walkthrough](../README.md) in a scratch checkout. Switch agents, then check whether you can resume without repeating the goal. Report missing context or installation problems in GitHub issues without private logs. No plugin telemetry.

The worker runs fixed commands in fresh terminals and does not read their output. Removing the plugin leaves the CLI and project history intact. To remove the default installation and agent integrations, run `sh "$HOME/.local/share/harness/install.sh" --uninstall` yourself in a terminal on that host.

## Release from the repository root

Use a single tag matching the Cargo package version, both plugin manifests and `orca/src/version.ts`. Update the installer digest in `orca/src/commands.ts` when install.sh changes. Mirror the skill from rust/data/skill into skills/harness as a regular file. The distribution test checks these invariants. Keep generated experiment binaries out of Git.

Run `orca plugin types .`, `npx -p typescript@5.9.3 tsc -p orca`, `orca plugin check .`, `orca plugin test .` and, after committing, `orca plugin release-entry .`. After the tag and release assets exist, run `cd orca && node smoke.mjs && node smoke.mjs --source` with Node 24+ and rustup. These tests use temporary homes.
