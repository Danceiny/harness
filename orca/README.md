# Harness for Orca

Install the full engineering CLI on your workspace host. Start a task in one agent and recover the goal, evidence and remaining work from another in the same checkout.

1. In Orca 1.4.247+ install **Harness** by Danceiny from Community Plugins once listed. For a local checkout run `orca plugin install .` at the repository root. Review the trusted worker, workspace read and terminal access request.
2. Open **Harness** in a trusted macOS or Linux workspace with a POSIX shell. Choose **Install full release** (curl, tar and SHA-256 tools) or **Build from source** (Git and Rust 1.85+). Both use the plugin's release tag. Check the host before confirming, including on SSH. If already installed, use **Check installation**.
3. Watch the new Harness terminal for the actual result. Setup installs the command, creates an engineer and wires detected agent tools for this OS user across projects. Add `~/.local/bin` to PATH, restart agents and review Codex hooks with `/hooks`.
4. Choose **Initialize project** once per workspace root and review the generated files. **Open full CLI** shows all commands. **Resume work** opens the task brief.

Try the [one-minute walkthrough](../README.md) in a scratch checkout. Switch agents, then check whether you can resume without repeating the goal. Report missing context or installation problems in GitHub issues without private logs. No plugin telemetry.

The worker runs fixed commands in fresh terminals and does not read their output. Removing the plugin leaves the CLI and project history intact. To remove the default installation and agent integrations, run `sh "$HOME/.local/share/harness/install.sh" --uninstall` yourself in a terminal on that host.

## Release from the repository root

Use a single tag matching the Cargo package version, both plugin manifests and `orca/src/version.ts`. Update the installer digest in `orca/src/commands.ts` when install.sh changes. Mirror the skill from rust/data/skill into skills/harness as a regular file. The distribution test checks these invariants. Keep generated experiment binaries out of Git.

Run `orca plugin types .`, `npx -p typescript@5.9.3 tsc -p orca`, `orca plugin check .`, `orca plugin test .` and, after committing, `orca plugin release-entry .`. After the tag and release assets exist, run `cd orca && node smoke.mjs && node smoke.mjs --source` with Node 24+ and rustup. These tests use temporary homes.
