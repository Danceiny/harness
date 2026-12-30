# Harness for Orca

[简体中文](README.zh-CN.md)

![Turn AI agents into an engineering team. Three robotic arms assemble one orange cube.](assets/cover.jpg)

## Open your workbench in the sidebar

The Orca plugin runs independently with a local Harness CLI on macOS and Linux. Open a local workspace and choose **Harness** in the sidebar.

1. If the CLI is missing or predates team operations, choose **Harness Tools → Install workbench CLI**. After confirmation, Git and Rust build a pinned revision into `~/.local/share/harness/orca/bin`. Your global CLI and agent settings stay intact. Return to **Harness** and refresh.
2. Review personal tasks, capture a new one or expand project progress and evidence. Use Compact to resume, claim work or post on the team blackboard. Pairing and continuously serving Android phones remain native app features.
3. The CLI owns identity and permissions. A first write may require registering the local graphical client channel, named `desktop` in the CLI. Register only if you trust local programs running as your OS user.

The trusted Node worker calls the CLI directly on the Orca host. The plugin stores language and reading preferences. Save drafts before switching workspaces. SSH workspaces keep the board local. **Harness Tools** terminal actions run on the selected host, so select a local workspace for the workbench CLI.

### Decide from Home

Home lists decisions across projects ahead of delivery risks. For matching merge requests the panel checks Git and GitHub CLI read-only. Confirmed merges drop out of Home. Unknown states stay under **Unverified**.

The first business option is the recommendation. A selection records intent only. The task agent must claim it, check existing permissions and record the observed result. Open **Decision history** to distinguish a receipt from execution. See [owner identity and execution](../docs/configuration.md#business-decisions-in-orca). Older CLIs still show existing approvals.

Run `node orca/management-trial.mjs` from the checkout. Ask an independent participant unfamiliar with the sample to open the printed loopback URL on the same machine, start the clock, list the decision questions verbatim, one per line, and submit. Save the displayed JSON with the commit and participant role. This exercise uses synthetic data and a simulated worker. Stop with Ctrl+C.

### Update the plugin

In **Harness Tools**, check the installed version and choose **Check for updates** or **Update plugin**. Save drafts first. Orca can reload the panel during installation. Reopen Tools to check the version. The workbench CLI, global CLI and other plugins are untouched.

Automatic updates are on by default. Orca can stop idle workers and gives them no reliable Quit event. Harness records the local runtime ID in plugin storage. After you exit and relaunch Orca, the first activation in the new runtime checks for an update. Closing a panel or restarting just the worker does not trigger it. Choose **Stop updates on Orca restart** to opt out.

Community installs check the public Orca community status file on GitHub. For folder installs keep the source folder and refresh it with a newer release. Git installs use Orca's update rules for the selected tag, branch or commit pin. Orca does not offer a separate preview for Git. Access changes require your review in Orca settings. A failed check can be retried with **Update plugin**. Development folders do not update installed copies.

### Task governance

Open **Task governance** to enable local indexing and scan a batch across projects. Filter activity by project, review the original tasks and source revisions, and undo a change together with its dependent records. Compact summaries and knowledge have separate views. Retention previews count protected and expired material without deleting files.

Backlog entries come from past sessions. Check the quoted request and source before choosing **Create task**. Confirmation queues the task in its original project without assigning it to an agent.

This view requires a CLI with `harness govern overview --json`. For older installations choose **Harness Tools → Install workbench CLI** and refresh.

### Install from source

To install from this source revision, run the following at the repository root and review the permission prompt.

```sh
stage=$(mktemp -d)
sh orca/package.sh "$stage/harness"
orca plugin install "$stage/harness"
```

## Two taps. One charge?

Open **Harness Tools → Run the double-charge demo** and confirm the temporary run. If the button is missing in your installed release, run this from the repository root on macOS or Linux with Git:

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

This is how the [team principles](../docs/principles.md) show up in a review. Harness Tools opens a terminal for this exercise.

## Install and start

1. In Orca 1.4.248+ install **Harness** by Danceiny from Community Plugins. For a local checkout use the staging commands above. Review the trusted worker, workspace and terminal permissions. The worker uses workspace write access to focus the new terminal when supported.
2. Open **Harness Tools** in a trusted macOS or Linux workspace with a POSIX shell. Choose **Install full release** (curl, tar and SHA-256 tools) or **Build from source** (Git and Rust 1.85+). Both use the plugin's release tag. Check the host before confirming, including on SSH. If already installed, use **Check installation**.
3. Watch the new Harness terminal for the actual result. If it stays in the background, open its tab. A repeated install request returns to the same tab. Close it after a failed attempt before trying again. Setup installs the command, creates an engineer and wires detected agent tools for this OS user across projects. Add `~/.local/bin` to PATH, restart agents and review Codex hooks with `/hooks`.
4. Choose **Initialize project** once per workspace root and review the generated files. **Open full CLI** shows all commands. **Resume work** runs `harness brief --resume` in a new terminal. It shows the current task, the last check and its evidence ID, the latest handoff and the next step. Include “Next: …” or “下一步…” in a checkpoint to leave a specific action. With an older CLI you get the handoff and a reminder to update.

Try the [first act](../README.md#the-first-act) in a scratch checkout. Switch agents, then check whether you can resume without repeating the goal. Report missing context or installation problems in GitHub issues without private logs. No plugin telemetry.

Harness Tools runs fixed commands in new terminals without reading their output. Removing the plugin leaves the CLI and project history intact. To remove the default installation and agent integrations, run `sh "$HOME/.local/share/harness/install.sh" --uninstall` yourself in a terminal on that host.

## Release from the repository root

Run `node --test orca/standalone.test.mjs` to test the staged plugin with a scratch account. This covers capture, checkpoint, restart, Compact, handoff, undo, history promotion and retention preview.

Use a single tag matching the Cargo package version, both plugin manifests and `orca/src/version.ts`. Update the installer digest in `orca/src/commands.ts` when install.sh changes. Mirror the skill from rust/data/skill into skills/harness as a regular file. The distribution test checks these invariants. Keep generated experiment binaries out of Git.

Run `make verify` on the full reviewed source, then `orca plugin types .`, `npx -p typescript@5.9.3 tsc -p orca`, `orca plugin check .`, `sh orca/test.sh`, `sh tests/orca-install.sh` and `sh tests/orca-release-tree.sh`. The Orca test runner is isolated from the Claude Code test suite.

Orca counts the entire tagged tree, including directories. Prepare a child commit of the reviewed main commit for the release tag. Only the experiment fixtures and the Android app stay behind on main: Orca refuses a release with binary files other than pictures, and the app carries Gradle's wrapper jar. Build the full CLI and both plugins from this same tag. In a clean checkout of the reviewed commit run the following before tagging.

```sh
set -eu
source_commit=$(git rev-parse HEAD)
tree=$(sh scripts/orca-release-tree.sh "$source_commit")
release=$(git commit-tree "$tree" -p "$source_commit" -m "Prepare release without experiments and the Android app")
dir=$(mktemp -d)
git worktree add --detach "$dir" "$release"
(cd "$dir" && orca plugin release-entry .)
git worktree remove "$dir"
printf 'Tag this release commit %s\n' "$release"
```

Then start the `Release` workflow on main with the reviewed commit's full id (`gh workflow run release.yml --ref main -f commit=<id>`, or Actions → Release → Run workflow). It builds every platform, and only when all are there makes this same child commit, tags it and publishes the release. Without an id it only tries the build. Pushing the tag by hand still works.

When GitHub-hosted runners are stuck in a long queue or have given a macOS build up, or when `main` has changed a workflow file since the reviewed commit (the workflow's own token is then refused when it pushes the tag with `refusing to allow a GitHub App to create or update workflow ... without workflows permission`), build and publish from this Mac and one Linux host instead. `scripts/release-local.sh` runs the same checks as `what is released`, builds the two macOS binaries here (arm64 natively, x86_64 cross-compiled and started under Rosetta), builds the two Linux binaries over ssh on the host you name (in a `release-local.*` directory under `/tmp`, or under `--linux-dir <dir>` when the host's `/tmp` is scanned for executables or is not writable; it removes only that directory on exit), verifies each, packs the same `harness-<tag>-<target>.tar.gz` files with `.sha256` and `SHA256SUMS`, makes the same release commit, pushes the tag with your own credentials and creates the release with the same previous-version notes check. It needs macOS with the command line tools and Rosetta, a Rust toolchain on `PATH`, `gh` logged in, and a Linux host with ssh and sudo for `musl-tools gcc-aarch64-linux-gnu`; that host must have about 4 GB plus 1 GB per cargo job (`RELEASE_LOCAL_JOBS`, default 2) of available memory, because a single rustc of the final crate exceeded 4.3 GB before finishing, and the remote script refuses to start when `MemAvailable` is lower (override: `RELEASE_LOCAL_MIN_MEMORY_MB`); pick a spare host rather than a production one, and on a shared host run the build inside a memory-capped scope (`MemoryMax`) so a shortfall kills only the build. `release.yml` remains the CI path.

```sh
sh scripts/release-local.sh <commit> --dry-run    # checks only: tag, targets, products already built
sh scripts/release-local.sh <commit> --no-publish # build, verify and pack into dist/; no tag, no release
sh scripts/release-local.sh <commit> --linux-host <ssh-host>             # publish
```

A workflow dispatched from main with an older commit whose `.github/workflows` differs from `main` now fails in `what is released` and says to dispatch again with `main`'s full id or to use this script. A tag pushed by `scripts/release-local.sh` starts the Release workflow, which sees that the release already exists and builds nothing; the script also cancels that run.

Within about an hour of the release, look up `danceiny/harness` in [Orca's status file](https://github.com/stablyai/orca-community-plugins/blob/main/status.json). `listed` with the new version means users can get it. `rejected` gives the reason, and Orca tells nobody else.

After the tag and release assets exist, run `cd orca && node smoke.mjs && node smoke.mjs --source` with Node 24+ and rustup. These tests use temporary homes.

Edit the fixture in `orca/handoff.sh`, then run `node orca/embed-demo.mjs` to refresh the worker copy. Run `node orca/demo-smoke.mjs` with the CLI on PATH or add `--download` to exercise temporary installation. Both paths use Node 24+ for the test runner only.
