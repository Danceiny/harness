# Desktop app

[简体中文](desktop.zh-CN.md)

A preview, built from source. There is no download, no signature and no installer yet, and the name may change.

The app is an acceptance desk. It answers three questions across all your projects:

- What waits for your decision, what it affects and how it is undone.
- The agent says it is done: is it? Each item shows its verdict, and each run its command, exit code, output and
  commit.
- Where does the next agent start? The last checkpoint, and the whole handoff.

It does not start agents, show diffs, edit anything or hold an account.

## Build and run

You need a current stable Rust and a harness CLI from this repository's `main`. On Debian or Ubuntu, install the web view first:

```bash
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev
```

Then, from a checkout:

```bash
cargo run --release --manifest-path apps/desktop/Cargo.toml
```

The app looks for the CLI in `$HARNESS_BIN`, the installer's place, `PATH`, then `~/.local/bin`. **See an example**
works without one: a scripted payment task that is stopped, fixed and accepted. Its verdicts and documents were
recorded from the real binary by `apps/desktop/record-demo.py`.

## What it shows

- **A pass only when it still holds.** If the code changed since the check, or git cannot tell, the item reads
  "Passed before the last change", not passed. Waived items are never green.
- **Decisions.** Each request shows what harness read itself, apart from what the agent says, which nobody checked.
  **Approve once** and **Deny**, once you have [allowed it](#allow-the-buttons). Until then the app
  copies the sentence, and you send it to the agent as a message of its own.
- **Menu bar.** The number is what waits for you: requests and blocked tasks. With none, there is no number.
- **Trouble.** A missing or old CLI, or a record that cannot be read, is said as such. The last board stays on
  screen, marked as old.

It reads through the [JSON commands](cli.md#json-for-another-program), never the files. Your answer to a request is
the only thing it passes to harness. It reads again when the window gets focus, and about every 15 seconds otherwise; less often if a reading
is slow. On macOS, closing the window leaves the menu bar item; on Linux it ends the app.

## Allow the buttons

Run this once, in your own terminal and not through an agent:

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
| macOS | Not run |
| Windows | Not supported |
