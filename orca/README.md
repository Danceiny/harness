# Harness for Orca

![Turn AI agents into an engineering team. Three robotic arms assemble one orange cube.](assets/cover.jpg)

## Two taps. One charge?

Open **Harness → Run the double-charge demo** and confirm the temporary run. If the button is missing in your installed release, run this from the repository root on macOS or Linux with Git:

```sh
sh orca/handoff.sh --try
```

The [script](handoff.sh) uses your existing CLI. If missing, `--try` permits a temporary v0.2.3 download with installer and archive checksum checks. Omit the flag to stay offline. The replay runs in a disposable checkout with its own home. No agent configuration changes, model calls or payment API.

| Check | Before | After the handoff | Expected |
| --- | ---: | ---: | ---: |
| Single tap | 1 | 1 | 1 |
| Same order twice | **2** | **1** | 1 |
| Two different orders | 2 | 2 | 2 |

**Challenge the claim.** A single payment works, yet a retry fails. The first session records the failed check and recommends holding the rollout.

**Reuse the lesson.** A second session recovers the handoff and failure ID, changes the fixture to count distinct orders and runs the same test. The two sessions are scripted. The CLI creates the evidence on your machine.

**Escalate the exception.** Ask the audience, “Can we ship now?” Sequential retries pass. Concurrent requests remain untested. The next engineer knows what to check before asking for approval.

## Try it with your own agents

1. In an initialized checkout ask the first agent: “Record the smallest failing case with `harness prove`. Leave a checkpoint with the next check. Stop before editing.”
2. Switch agents in the same checkout using the same engineer home. Choose **Review handoff & evidence**. Ask “Which claim failed? Give me the evidence ID and one untested case.” Compare the answer with the terminal.
3. After the fix, ask the second agent to run the original check again. Keep the regression test in the repository. Count how many times you had to restate the goal.

This is how the [team principles](../docs/principles.md) show up in a review. The panel opens a terminal. It cannot read its output or approve a release.

## Install and start

1. In Orca 1.4.247+ install **Harness** by Danceiny from Community Plugins. For a local checkout run `orca plugin install .` at the repository root. Review the trusted worker, workspace read and terminal access request.
2. Open **Harness** in a trusted macOS or Linux workspace with a POSIX shell. Choose **Install full release** (curl, tar and SHA-256 tools) or **Build from source** (Git and Rust 1.85+). Both use the plugin's release tag. Check the host before confirming, including on SSH. If already installed, use **Check installation**.
3. Watch the new Harness terminal for the actual result. Setup installs the command, creates an engineer and wires detected agent tools for this OS user across projects. Add `~/.local/bin` to PATH, restart agents and review Codex hooks with `/hooks`.
4. Choose **Initialize project** once per workspace root and review the generated files. **Open full CLI** shows all commands. **Resume work** opens the task brief.

Try the [first act](../README.md#the-first-act) in a scratch checkout. Switch agents, then check whether you can resume without repeating the goal. Report missing context or installation problems in GitHub issues without private logs. No plugin telemetry.

The worker runs fixed commands in fresh terminals and does not read their output. Removing the plugin leaves the CLI and project history intact. To remove the default installation and agent integrations, run `sh "$HOME/.local/share/harness/install.sh" --uninstall` yourself in a terminal on that host.

## Release from the repository root

Use a single tag matching the Cargo package version, both plugin manifests and `orca/src/version.ts`. Update the installer digest in `orca/src/commands.ts` when install.sh changes. Mirror the skill from rust/data/skill into skills/harness as a regular file. The distribution test checks these invariants. Keep generated experiment binaries out of Git.

Run `orca plugin types .`, `npx -p typescript@5.9.3 tsc -p orca`, `orca plugin check .`, `orca plugin test .` and, after committing, `orca plugin release-entry .`. After the tag and release assets exist, run `cd orca && node smoke.mjs && node smoke.mjs --source` with Node 24+ and rustup. These tests use temporary homes.

Edit the fixture in `orca/handoff.sh`, then run `node orca/embed-demo.mjs` to refresh the worker copy. Run `node orca/demo-smoke.mjs` with the CLI on PATH or add `--download` to exercise temporary installation. Both paths use Node 24+ for the test runner only.
