# RSI adapter

Recursive self-improvement hosts ([Gear](https://github.com/rsi-gear/gear),
[Sage](https://github.com/ZHangZHengEric/Sage), [RRSI](https://github.com/google-research/rrsi),
[RSIComposer](https://github.com/FreedomIntelligence/RSIComposer), …) may **propose** changes to how an
engineer works. harness remains the authority for **evidence, authorization, economics fitness, and
what is kept**.

This page is the contract. Rust surface: `harness::rsi` (candidates) and `harness::rsi_seeds` (replay
seeds). CLI: `harness rsi check|adopt|seeds`.

## What an RSI host may change

| Allowed target | Examples | Path after accept |
|---|---|---|
| Playbook / skill text | method pages under data/playbooks | owner-decision ask → human edits |
| Tool notes / generated tools | `tools.toml`, M14 artifacts | owner-decision ask → `tool note` / generate |
| DoD check proposals | new check ids with replay evidence | instruct `harness evolve` replay/keep |
| Org pack / skill drafts (0.5) | `pack:<id>` targets in manifest | owner-decision → org pack worktree + `rev` bump |
| Hook policy parameters | tripwire standing, recall limits | owner-decision ask → config diff |

## What an RSI host must not do

- Auto-promote a candidate into the live engineer home without keep/revert evidence.
- Bypass `auth` or rewrite standing grants.
- Treat recalled OpenViking / Mem0 text as a completed DoD item.
- Edit agent vendor settings in ways that dual-install a second stop gate (see
  [landscape](integrations-landscape.md#same-layer-peers-coexist--contrast)).
- Set `auto_adopt: true` — the adapter refuses it.

## Submission shape

One candidate is a directory (often a git worktree) plus a manifest:

```json
{
  "schema": "harness.rsi.candidate/v0",
  "id": "cand_…",
  "host": "gear|sage|rrsi|rsicomposer|other",
  "hypothesis": "one sentence the host claims will improve the suite",
  "targets": ["playbook:intake", "tool:verify"],
  "bad_evidence": ["ev_…", "ev_…"],
  "good_evidence": ["ev_…"],
  "suite": "optional suite id or path",
  "diff_ref": "git commit or worktree path"
}
```

Rules enforced by `rsi::validate_submission`:

1. `schema` must be `harness.rsi.candidate/v0`.
2. `bad_evidence` and `good_evidence` are non-empty lists of evidence ids that **exist** under
   `~/…/evidence/<project>/<day>/<id>/` (or legacy flat `*.json`), or are marked `external:…`.
3. `targets` is non-empty; each entry names a kind harness knows (`playbook:`, `tool:`, `check:`,
   `config:`).
4. No `auto_adopt: true` field — adoption is always a separate harness step.

## Adoption path

```text
RSI host → write candidate + manifest
         → harness rsi check <dir>
         → harness economics score --json > before.json   # optional fitness baseline
         → harness rsi adopt <dir> [--baseline before.json]
              check:*  → print evolve replay/keep instructions (nothing written)
              playbook:* / tool:* / config:* → owner-decision ask on the focused task
         → human / evolve keep | revert
```

`--baseline` refuses adopt when the focused task's Score regresses reward indicators or fails
asks/attention hygiene — same fitness door as [`evolve keep`](economics.md#rsi-and-evolve-score-as-fitness).

## Relationship to evolve / economics

| Mechanism | Job |
|---|---|
| `evolve` | Inner engineering discipline: perceive → propose → prove → keep |
| RSI host | Outer search over many candidates and suites |
| This adapter | The seam: candidates enter only with auditable bad/good evidence |
| `economics` Score / ΔScore | Fitness for keep and for `rsi adopt --baseline` |

harness does not implement GEPA, OPRO, ACE, or RRSI search. It accepts their **outputs** when those
outputs carry evidence.

## Replay seeds (RSI-001)

A replay seed is a task cut from history that **fails on its starting tree and passes on the fix**:
the generator sees only the task and the start SHA, the verifier owns the hidden acceptance. The
catalog lives in [`rsi/`](../rsi/README.md): generator-facing cards in `rsi/seeds/`, hidden
acceptance scripts and reference metadata in `rsi/hidden/`, the split and groups in
`rsi/manifest.json`, screened-out candidates and gaps in `rsi/gaps.json`.

| Command | What it does |
|---|---|
| `harness rsi seeds` | Validate the catalog and the split, then print the splits, groups, screened-out candidates and gaps |
| `harness rsi seeds --report` | The same report printed on request |
| `harness rsi seeds --blind <dir> [--split exploration\|holdout\|all]` | Write the generator bundle: opaque ids, start SHA, task, environment, start-tree export commands; refuses a bundle that leaks a reference fix, hash, assertion or private log |
| `harness rsi seeds --verify [--repo <path>] [--only <id>] [--target-dir <path>]` | Check out each seed's start and fix commits in scratch worktrees, build `harness` in each, run the hidden acceptance: holds only when the start tree fails and the fix tree passes |
| `harness rsi seeds --json` | The catalog and gaps as JSON |

Isolation: the generator gets the blind bundle and `git archive <start_sha>` (no `.git`, no later
commits), never `rsi/hidden/`. The validator refuses answer fields, private log markers, unknown
groups, variants outside their original's group, a holdout problem with no exploration seed, and
descriptions that repeat a hidden assertion or name a fix commit. It is a file and manifest boundary,
not a sandbox: a generator with the full history or the network can still read later commits.
