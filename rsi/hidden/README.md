# Verifier-only side of the replay seeds

Nothing in this directory is shown to the task generator. It holds, per seed, the hidden acceptance
script (`accept.sh`), the reference metadata (`reference.json`: group, problem, split, origin,
`fix_sha`, fix commits, tree hashes, hidden assertions) — the reference answer side of the split.

The generator-facing side is `../seeds/<id>.json`: start SHA, task description and environment only.

## The rule

- `rsi/seeds/` — the only seed directory a generator may read. Files there never name a fix commit,
  changed paths, a hidden script or an assertion; `harness rsi seeds` refuses a card that does.
- `rsi/hidden/` — hidden acceptance scripts and reference metadata. Read by the verifier only.
- `rsi/manifest.json` and `rsi/gaps.json` — verifier-side catalog and screening record.
- `harness rsi seeds --blind <dir>` — writes the generator bundle: opaque ids (`rsi-<8 hex>`), start
  SHA, task and environment. The command refuses to write a bundle (manifest included) that contains
  a `fix_sha`, an original seed id, an assertion sentence, `accept.sh`, `hidden/`, a diff key or a
  private log marker, and holds back a task whose starting tree is another bundled task's fix — two
  such starting trees differ by exactly that fix.
- Editing an `accept.sh` or its assertions means re-verifying that seed against its recorded trees
  (`harness rsi seeds --verify --only <seed-id> --repo <local-clone>`): a script that follows main's
  wording stops describing the tree it was written for. See
  [`../README.md`](../README.md#editing-a-hidden-acceptance).
- Exporting the starting tree: `git archive <start_sha> | tar -x -C <workdir>` gives the generator a
  tree with no `.git` and no later commits; a normal clone of `main` would hand it the fix.

## Running one seed by hand

```sh
sh rsi/hidden/<id>/accept.sh <path-to-harness-binary>
```

It exits 0 when every hidden assertion holds and non-zero otherwise. It runs in a scratch directory
of its own (`mktemp -d`) with `env -i` for the binary under test, so it never touches the real
`~/.harness` or the real agent-tool settings.
