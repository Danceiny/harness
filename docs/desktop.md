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
- **Decisions.** The app cannot approve. It copies the sentence, such as `approve R-… once`, and you send it to the
  agent as a message of its own; harness then checks it as always ([authorization](authorization.md)).
- **Menu bar.** The number is what waits for you: requests and blocked tasks. With none, there is no number.
- **Trouble.** A missing or old CLI, or a record that cannot be read, is said as such. The last board stays on
  screen, marked as old.

It reads through the [JSON commands](cli.md#json-for-another-program), never the files, and writes nothing to
harness. It reads again when the window gets focus, and about every 15 seconds otherwise; less often if a reading
is slow. On macOS, closing the window leaves the menu bar item; on Linux it ends the app.

## What was verified

| Where | What was run |
|---|---|
| Linux (Ubuntu 24.04, virtual display) | The window against a real CLI and a scratch home: overview, task, evidence, copying, refresh after a change from outside, the example, a changed evidence record, and a missing, old and damaged source. The tray count and menu were read over D-Bus, not seen in a desktop |
| macOS | Not run |
| Windows | Not supported |
