# H3 live · Environments reclaimed with real things

**Conclusion first.** With a real docker daemon, a real Chromium and real node processes, what a session
started is given back when the session ends or its agent is killed, and what was started outside the
session is not touched. The agent is still a stand-in: no live agent tool session has been run here.

| Script | What the session starts | Checked afterwards |
|---|---|---|
| `stand-in-docker.sh` | `docker run -d busybox sleep 600`, a background `python3 -m http.server`, and `docker compose up -d` on a project whose service `old` was up before the session | its container, server and the compose service `new` gone; a container started outside any session and `old` still run |
| `CRASH=1 stand-in-docker.sh` | the same, then the agent is killed with `SIGKILL` | the next session's first hook gives both back; the other container still runs |
| `stand-in-frontend.sh` | a headless browser with a debugging port, `node --watch`, a dev server that forks a worker | every process below the three gone, the browser's helpers included (14 on the run below); a dev server started outside any session still runs |

Nothing is registered by hand. The hooks register from what the commands printed (the full container id) and
from the processes that carry the session's id, and for compose from what compose lists in the command's directory and
the engine says was made there after the session began; `session-end`, or the next hook after a crash, gives them back.

## Reproduce

```sh
sh experiments/h3-live/stand-in-docker.sh target/debug/harness /tmp/h3-docker
CRASH=1 sh experiments/h3-live/stand-in-docker.sh target/debug/harness /tmp/h3-crash
sh experiments/h3-live/stand-in-frontend.sh target/debug/harness /tmp/h3-frontend
```

Each exits 0 only when the session's things are gone and the outsider still runs. They need a docker daemon on
the default socket, node, a Chromium or Chrome, python3 and git; every command runs in a scratch `HOME` and
`HARNESS_HOME` under the directory given. CI runs all three on its Linux runner, after `make verify`.

## The stand-in

An agent tool, as harness sees one, is a process that is not a shell, above the hooks and the commands
(`rust/tests/reclaim.rs` uses the same). Here it is `/bin/sh` under another name. Each command runs in a shell
of its own that returns at once, as an agent tool's Bash call does, so what it left in the background is no
longer below the agent when the post-tool hook reads the process table. The hooks get the JSON Claude Code
sends.

## What was run

On 2026-12-28, on Linux as root, at `b32b4359` plus this change: docker 29.10.2 (overlayfs, containerd
snapshotter, compose v5.8.1), Chromium 1243 from Playwright's install, node 22. All three scripts passed.

## What this cannot show

- **A live agent tool.** A real `claude -p` session with the hooks installed was prepared
  (`live-claude.sh`) but not run here: it needs a session run without permission prompts, which was not
  allowed in the environment that wrote this. Whether Claude Code passes `HARNESS_SESSION` on to the
  processes its Bash tool starts, and how long its `SessionEnd` hook may run, are what it would show.
- **A container made in the session's first second.** The start is written to the second, so such a container is
  reported as unknown and stays. The first run of `stand-in-docker.sh` found the reason: `old`, made in the same
  second as the session's start but before it, was taken as the session's and removed.
- **macOS.** Its programs hide their environment, so a process cannot be tied to its session there.
