# git worktrees and LayerFS, side by side on one machine

[简体中文](README.zh-CN.md)

One script for a Mac and for a Linux VPS. It takes this repository as the project, gives three writers a
workspace each in both arms, lands their work on `main` through harness's publish check, then breaks things.
**No agent and no model runs**: small scripts stand in for the writers, and the hook events are written by hand
in the form Claude Code sends.

## Run it

From a clone of this repository, on each machine, as an ordinary user (LayerFS does not mount on the host as root):

```sh
experiments/layerfs-demo/demo.sh check    # what is missing; changes nothing
experiments/layerfs-demo/demo.sh build    # once: harness and LayerFS from source
experiments/layerfs-demo/demo.sh run      # about a minute; writes report.md
experiments/layerfs-demo/demo.sh clean    # unmount and delete it all
```

| | macOS | Linux |
|---|---|---|
| To build | Xcode command-line tools, rustup with Rust 1.85.1 | `build-essential pkg-config libssl-dev fuse3 git`, rustup with Rust 1.85.1, Docker Engine for this user, Python 3.11 |
| Pulled by `build` | the LayerFS source and crates | the same, and the images `rust:1.85.1-bookworm` and `node:24-bookworm` |
| Mount | NFS on the loopback | FUSE; a container-type VPS without `/dev/fuse` will not do |

`check` says how to get each missing thing and installs none of them. Everything the script makes is in `~/hl-demo`
(set `DEMO_DIR` for another place, with a short path), with harness homes and a LayerFS root of its own:
`~/.harness`, `~/.layerfs`, your git settings and your agent tools are not touched.

- `run --full` also runs `make verify` once in each arm. It takes many minutes and a clone with the whole history.
- `run --kill-daemon` kills the demonstration's own LayerFS daemon on macOS too. On Linux that is always done; on
  macOS a dead NFS mount can hang whatever looks at it for a while, so it is asked for.

## What it checks

| Check | git worktree | LayerFS |
|---|---|---|
| The installed dependency, which git ignores, is in a new workspace | no | yes |
| Publishing before any verification | refused | refused |
| The exact command after a pass | allowed: the remote is a folder here. A hosted one asks | asks |
| Publishing after `main` moved | refused, by harness and by git | refused, by harness and by LayerFS |
| The ignored dependency breaks after a pass | the old pass stands, and git carries nothing of it to `main` | the gate runs again and fails; publishing it is refused |
| The gate is weakened to `true` | refused | refused |
| The writer is killed | its files stay | its files stay |
| The LayerFS daemon is killed | there is none | **uncommitted work is lost**; commits stay |

The script exits 1 when a result differs from this table. Times and disk use are printed as measured, once: they are
no benchmark. The gate in the first part is a small stand-in, not harness's own.

What it does not show: a real agent session, Sandboxes, PostgreSQL Stores, or several machines on one Store.
