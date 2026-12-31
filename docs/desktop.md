# Desktop app

[简体中文](desktop.zh-CN.md)

## Install on macOS

[Harness Desktop v0.0.1](https://github.com/Danceiny/harness/releases/tag/desktop-v0.0.1) includes the CLI. You can install it without a GitHub account, Terminal or developer tools.

1. Choose Apple menu  → **About This Mac** and download the disk image for Apple silicon (M series).
   - **Apple silicon (M series)** · [Harness-arm64.dmg](https://github.com/Danceiny/harness/releases/download/desktop-v0.0.1/Harness-arm64.dmg) · [SHA-256](https://github.com/Danceiny/harness/releases/download/desktop-v0.0.1/Harness-arm64.dmg.sha256)
2. Open the DMG, drag **Harness** to **Applications**, then eject the disk image.
3. Open **Harness** from Applications. Choose **See an example** to explore, or capture your first task with **Capture**.

**Intel Macs:** the app ships for Apple silicon only, and the CLI's Intel releases have ended. Build from source with `install.sh --source` on a Rust toolchain (1.85 or later).

In Orca, open the same workbench in the [sidebar](../orca/README.md).

**Upgrading from preview 0.5.2?** The first stable version starts at 0.0.1. Quit Harness with ⌘Q and replace the existing copy in its original folder. If you built it from source, look in `~/Applications`. This keeps your tasks and avoids two copies in Spotlight.

After closing the window, reopen it from the Dock or menu bar. Moving the app to the Trash leaves your tasks intact.

### Update from the menu bar

Desktop v0.0.1 requires one more manual installation when the first [update-enabled DMG](../apps/desktop/UPDATE.md) ships. By default, Desktop downloads the DMG from GitHub and checks its SHA-256 checksum against the one published alongside it. This detects download corruption and relies on the GitHub release being trustworthy. Builds with an embedded update public key require a signed ZIP and never fall back to a DMG if verification fails.

The app checks on launch and every six hours. Choose **Check for Updates** in the Harness menu bar item to check sooner. After verification, choose **Update and Restart Now** or quit normally to install. Closing the window leaves the app running. Restarting interrupts phone connections briefly. The bundled CLI updates with the app. Separate installations stay unchanged.

Clear **Automatically Update on Quit** to stop background checks and installation on exit. You can still check and restart manually. This choice survives reinstalling the app.

If a download, checksum or signature check fails, choose **Retry**. Quitting mid-download leaves the current app in place. If installation fails, reopen the app to try again and check that you can write to its parent folder.

### What if macOS cannot verify the developer on first launch?

This build uses an ad hoc signature and has no Apple notarization. If macOS cannot verify the developer or check Harness for malware, proceed only if you trust the download above and know the app has not been altered.

1. Dismiss the alert. Open Apple menu  → **System Settings** → **Privacy & Security**.
2. Scroll down to Security. Find the message naming **Harness** and click **Open Anyway**.
3. Authenticate if prompted, then click **Open**. You can usually double-click Harness next time.

**No Open Anyway button?** Try opening Harness from Applications again, then immediately return to Privacy & Security. On a managed Mac, your administrator may restrict this option.

**Stop if macOS says the app will damage your computer, is damaged or contains malware.** These steps do not apply to those warnings. See [Apple’s guidance](https://support.apple.com/en-us/102445).

## Daily use

**Workbench** shows decisions, handoffs and your own next actions. Capture a question in one line. Use **Update progress** to record a conclusion, next step or delivery date. Clear the personal follow-up flag to keep tracking an outcome in Progress without a reminder.

**Projects** can span repositories. For example, put both “Confirm settlement terms” and “Decide whether to open the pilot” under “Supplier coverage / Meituan”. Open a project to inspect subprojects and individual commitments. Existing tasks keep the project recorded at creation. Execution branches fold under the outcome. Decisions on those branches remain visible.

Repeated questions about impact, blockers, commitments or evidence bring those details forward. This uses recent local drill-downs and topics inferred from short questions associated with a task. Display preferences are scoped to the engineer and project. They change neither authority nor acceptance rules. Previously inspected commitments with no changes fold away. Blockers remain visible.

**Compact** shows decisions, checkpoints, next steps and open checks. Generate a brief for the selected task without changing session focus. Review paths and authorization details before copying it. Full handoff and evidence remain available in the task.

In **Progress**, filter by Open, Blocked, Questions or Closed. Tasks whose reminders were cleared by an older version remain under Open with the last issue in their details. In Blocked, search or filter by Overdue before selecting visible tasks. Browsing starts no agent.

**Automatic GitHub reconciliation** runs at launch and five minutes after each check. For active tasks titled `Issue #123 … (PR #456)`, the desktop uses a signed-in GitHub CLI to confirm that the same repository merged the linked PR and closed the issue as completed. The branch must match, the checkout must be clean and the attested local commit must belong to that PR. Multi-repository tasks, pending questions or approvals and outstanding checks are left alone. An offline check retries on the next cycle.

Find these tasks under Closed. GitHub delivery is recorded separately from local acceptance. Sync never runs the gate, sends messages, changes GitHub or cleans up the checkout. Use `harness task focus <id>` to resume work.

**Check progress**. Opening a task detects the local Orca CLI and matches chats by workspace. **Progress** reads existing records without sending a message or starting an agent. If the latest question is unanswered, the last response is labeled **Previous reply**. The window indicates when the latest 100 entries contain no text reply.

**Task progress** and **View chat** update automatically while open. The next read starts about 5 seconds after the previous one finishes while working or waiting for a reply, or about 12 seconds otherwise. Closing the window stops refreshes. If the match is ambiguous, choose and check the recipient first. If the CLI is missing, install and start Orca, then click **Retry**.

**Accept and close a task**. Once the [buttons are allowed](#allow-the-buttons) on the desktop's own registered channel, the **Checks** tab of an open task can move it on. **Confirm** records your own check of an item that has no command. An item with a command passes only when **Run checks** runs it. **Waive** needs a reason, which stays on the record. **Update handoff** adds a note for whoever comes next. **Ask agent** puts the open items into an Orca draft for you to send. **Accept and close** is available once every check holds on the current code; it asks for the outcome and runs every check again before closing. If the task or its code changed since it was shown, or the folder does not match, the step is refused and you read it again. Until `desktop` is registered the Checks tab names `harness auth channel desktop` and offers no write controls; registering another channel such as `phone` does not unlock them, and the phone sees the checklist read-only. Items that need a particular run or another reviewer session stay on the command line.

**Send a message**. In task details, **Blockers** and **Continue** send immediately and may start work and use tokens. Hover to preview the message. **Continue** asks the agent to check prerequisites, proceed and verify if possible, or report what is missing. Use **View chat** to compose your own message. A successful send only means Orca accepted it. Check the conversation before resending after uncertain delivery.

- **Check blockers** shows what is missing, who needs to reply and which decisions you can make. Use **Review request** for pending approvals. For explicit PR numbers with an identifiable local GitHub origin, the app checks merge status through your signed-in GitHub CLI. A merge may still need verification.
- **Check and continue** gives each eligible task to your configured agent for up to ten minutes, using tokens. The agent receives task context, the obstacle and any linked reply. It is asked to verify the obstacle first and take one reversible local step with tests only if clear. Select only trusted projects. A busy or missing folder, branch mismatch or changed task stops that item.
- **View results** lists reported changes, checks and remaining needs by task name. Unconfirmed progress leaves the task in place. Review the report before accepting the work. The check does not grant approval, answer questions or close tasks.

**Impact** shows the last 7 or 30 days of local activity. Each standing grant hit counts as one avoided decision. Reusing a one-time approval adds nothing. Time saved uses an adjustable 30 seconds per decision. Estimated prompt tokens cover only the omitted question at roughly one token per four ASCII characters or one other character. Recorded usage loads separately and includes input, output, cache writes and cache reads. Missing usage shows a dash. Cache reads are reported separately from savings.

Open **Inbox** to see approvals and direct questions. Select a task for its checks and handoff notes. In narrow windows, use the top-left menu to change projects.

| Action | Shortcut |
|---|---|
| Search titles, IDs, project paths and branches | ⌘K |
| Move between items | ↑ / ↓ |
| Focus on the selected item | Return |
| Leave focus mode or dismiss navigation | Esc |

The workspace lists local tasks using the default priority rules and checks only the selected task’s working tree. The CLI board also considers custom project priorities and manual ordering, so the order can differ.

**If local tasks time out**, click Retry. You can browse the last successful read if available. Wait for a fresh read before answering requests. See an example uses separate data and cannot change real tasks.

The app is an acceptance desk. It answers three questions across all your projects:

- What waits for your decision, what it affects and how it is undone.
- The agent says it is done: is it? Each item shows its verdict, and each run its command, exit code, output and
  commit.
- Where does the next agent start? The last checkpoint, and the whole handoff.

An agent launched with **Check and continue** can edit local project files. Approvals are separate.

<details>
<summary>Developer option — build from source</summary>

On macOS, install stable Rust and Xcode Command Line Tools. From the repository root run `./apps/desktop/Install.command` for a user-local build or `./apps/desktop/package-macos.sh` for a DMG for your architecture.

You need a current stable Rust and a harness CLI from this repository's `main`. On Debian or Ubuntu, install the web view first:

```bash
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev
```

Then, from a checkout:

```bash
cargo run --release --manifest-path apps/desktop/Cargo.toml
```

The app looks for the CLI in `$HARNESS_BIN`, the bundled Mac CLI, the installer's place, `PATH`, then `~/.local/bin`. **See an example**
works without one: a scripted payment task that is stopped, fixed and accepted. Its verdicts and documents were
recorded from the real binary by `apps/desktop/record-demo.py`.

</details>

## What it shows

- **A pass only when it still holds.** If the code changed since the check, or git cannot tell, the item reads
  "Passed before the last change", not passed. Waived items are never green.
- **Decisions.** Each request shows what harness read itself, apart from what the agent says, which nobody checked.
  **Approve once** and **Deny**, once you have [allowed it](#allow-the-buttons). On first use choose **Enable decisions** and confirm in the system prompt.
- **Menu bar.** The number is what waits for you: requests and blocked tasks. With none, there is no number.
- **Trouble.** A missing or old CLI, or a record that cannot be read, is said as such. The last board stays on
  screen, marked as old.

It reads through the [JSON commands](cli.md#json-for-another-program), never the files. The CLI also handles task updates and decisions. It reads again when the window gets focus, and about every 15 seconds otherwise; less often if a reading
is slow. On macOS, closing the window leaves the menu bar item; on Linux it ends the app.

## Allow the buttons

On macOS choose **Enable decisions** and review the system prompt. Enabling the desktop does not approve a pending request.

You can also run the command below in your own terminal.

With only the DMG installed, replace the leading `harness` below with `/Applications/Harness.app/Contents/MacOS/harness`.

```bash
harness auth channel desktop
```

After that the app shows **Approve once** and **Deny**. harness checks each answer:

- A red line, such as a publication or a deletion, needs its target typed first.
- An answer counts only for the request as the app showed it. If it is another one by now, you read it again.
- An approval is for one use and never adds up to a standing grant. A [credential](authorization.md#credentials-by-name)
  is the exception: its yes holds as long as the request says, and the button reads **Approve as described**.
- A change to the project contract that [several worktrees wait for](authorization.md#answering) is one entry, and one
  answer settles it for all of them. The request says so, not how many they are; `harness auth list` does.
- An app that an agent started is refused.

`harness auth channel desktop --remove` takes it back.

**What this rests on.** The name `desktop` is not a secret. What tells you from an agent is the same
[best-effort](authorization.md#what-it-does-not-catch) reading of processes that guards your terminal. An agent that
controls your mouse and keyboard can press the button as it can type in your terminal. If you give an agent
control of your screen, leave this off.

## Your phone

**Phone** pairs the [Android app](android.md) with this one. Until you do, the app listens on no port.

## What was verified

| Where | What was run |
|---|---|
| Linux (Ubuntu 24.04, virtual display) | The window against a real CLI and a scratch home: overview, task, evidence, copying, approving a red line, denying, the refusal of an app started by an agent, refresh after a change from outside, the example, a changed evidence record, and a missing, old and damaged source. The tray count and menu were read over D-Bus, not seen in a desktop |
| macOS | Mounted both DMGs, copied the app and checked signatures. On Apple silicon, tested search, verdicts and handoff in a browser with the bundled CLI and 150 temporary tasks. The Intel image was retired after v0.0.1: the app ships for Apple silicon only. |
| Windows | Not supported |

## Team

Open **Team settings** to host a team locally or join by invitation. For a [self-hosted service](team-network.md) deploy on the destination machine, then review the invitation, endpoint, identity and expiry on your own computer. To migrate, check a new service on the same transport before switching. The old server redirects returning members. If that address becomes unavailable, the owner can privately provide a member’s recovery code.

Offer an outcome for claim after reviewing the title, initiative, identifier and dates. The review time brings unclaimed work back to its author. The delivery time records a separate commitment. The service confirms ownership even while the author is offline. Use a transfer to move a work copy. The blackboard holds time-limited announcements and decisions.

Enable wake-up to recheck new verified replies within a daily budget. Pause an individual task or disable wake-up in team settings. A reply grants no extra authority.
