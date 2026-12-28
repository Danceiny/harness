# Frontend submodule experiment

Opt-in research tools for [the roadmap](../../docs/layerfs-roadmap.zh-CN.md).
Use Python 3.9+, Git, Node/npm and LayerFS 2.0.1 with host mounts. Use a
private disposable directory on each machine, a fresh HOME, and an already
installed CLI on PATH. Only run reviewed builds. Build scripts execute code.
Never publish inputs, raw logs, lockfiles, mount state or private identifiers.

From the disposable directory, set S to this script directory. Set PARENT
and MODULE to a local trusted checkout and relative gitlink. Select only
reviewed inputs, adding project-specific configuration as needed. Check
the export for embedded secrets before transfer. Use the same export
on each machine. Install native dependencies locally on each host.

```sh
umask 077
mkdir home
export HOME="$PWD/home" HARNESS_HOME="$PWD/home/har"
python3 "$S/export.py" "$PARENT" "$MODULE" src src public index.html package.json package-lock.json vite.config.ts
(cd src && npm ci --ignore-scripts --no-audit --no-fund && npm run build) || exit 1
python3 "$S/bench.py" src first
python3 "$S/bench.py" src second --backend source
(cd "$S" && python3 -B -m unittest)
```

The reference build warms the npm cache. Each root must be new. The driver
reconstructs a local superproject with a real gitlink to the sanitized files.
The Git arm creates detached parent worktrees, initializes the submodule and
installs offline in parallel. The LayerFS arm imports one recursive clone with
a single offline install, then forks and mounts branches serially. The source
control imports without dependencies and installs per mount. All builds run
in parallel. Input changes invalidate the single-producer marker. A failed
partial import requires a new root. No global cache is registered.

For a two-agent replay use a project where public/ is copied to dist/.
Launch these separately from the same directory, one per agent, once per
prepared pair. Each writes a unique asset, synchronizes before each build,
verifies its own output and compares all remaining files to the reference.

```sh
python3 "$S/agent.py" first first 0
python3 "$S/agent.py" first first 1
```

Report batch time through the last successful build, excluding verification
and teardown. Child CPU omits detached services. Reject partial batches,
missing recovery fields or non-overlapping replay intervals. The recovery
probe kills its own writer and explicitly discards a visible tail after a
checkpoint. It does not simulate a daemon crash. Only discard these disposable
branches. After replay confirm unmounts, stop only this root's machine or
daemon and remove the scratch directory. If an operation hangs, preserve
the mount for inspection and avoid recursive deletion.

Validate overlap and export relative times with `python3 "$S/replay_report.py" first`.

For the separate Mac external-dependencies control, initialize a LayerFS
store s and project s/h from the source-only recursive clone under a fresh
root M (LAYERFS_ROOT=M/lr). Supply two separate, fully installed local
node_modules trees at M/deps0 and M/deps1, outside the mount. A symlink to
each private tree is sufficient. Run each agent with Git root first,
LayerFS root M and `--external`. This measures warm builds only and cannot
be counted as successful prepared-environment import. The CLI import timeout
stays at 300 seconds. Fresh branches, fresh roots and writable public/ are
required. On failure inspect private logs on the host. Never commit them.
