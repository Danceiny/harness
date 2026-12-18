# Porting lane: poteto gaps (parallel to 0.2)

Status: library modules started on branch `rust/poteto-gaps` from tip `336f6b7`. The 0.2 working tree stays untouched. CLI wiring waits until the command surface on 0.2 lands.

## Spec

Plain-language table in `docs/design-brief.md` under **Poteto gaps**. Cursor support is out of scope.

## Built

| Module | Role |
|---|---|
| `decisions` | `decisions.tsv` beside the task; keep/discard/pending; `resolve`; `problems` + `show_work` |
| `intake` | goal + done + evidence → draft (playbook match, DoD/checks); `commit` → `tasks::create` |
| `comments` | Comment Sicko scanner: restating comments vs decision comments |
| `formal` | `.harness/formal/<name>/` skeleton; `check` calls `tlc` when present; `suggested` heuristic |
| `interrogate` | read-only review; mouth-only challenges dropped; failing evidence required |
| `correct` | `replay` / `prove_then_promote` — check must fail on bad commit, pass on good, then promote |

## Wired

- Stop gate (`hooks::stop`) refuses trailing pending decisions and keep-without-evidence.
- Stop gate requires an interrogate report when the task goal/DoD asks for interrogate/adversarial review; open findings block the stop.
- `route::drive` records each pass: fail→discard, unchanged tree→keep, changed tree→pending; continue prompt names pending decisions.
- Temporary CLI in `main.rs` (until 0.2 command surface merges): intake, decision, comments scan|apply, formal, interrogate, correct.
- Playbooks `comments.md` and `formal.md` embedded via `data.rs`.
- Smoke: `sh rust/tests/poteto_smoke.sh`

## Not in this lane yet

- Replace temporary `main.rs` with the real 0.2 `cli`/`commands` once that port lands
- Sharing scratch-worktree helpers with the in-flight `evolve` lane (duplicate until merge)

## Tests

```sh
cd rust
cargo test --lib decisions::tests -- --test-threads=1
cargo test --lib intake::tests -- --test-threads=1
cargo test --lib comments::tests -- --test-threads=1
cargo test --lib formal::tests -- --test-threads=1
cargo test --lib interrogate::tests -- --test-threads=1
cargo test --lib correct::tests -- --test-threads=1
```
