# Porting lane: poteto gaps (on rust/v0.2-w5)

Status: rebased onto `rust/v0.2-w5` (full CLI + evolve + golden). Library modules and the poteto
command surface live on branch `rust/poteto-gaps`.

## Spec

Plain-language table in `docs/design-brief.md` under **Poteto gaps**. Cursor support is out of scope.

## Built

| Module | Role |
|---|---|
| `decisions` | `decisions.tsv` beside the task; keep/discard/pending; `resolve`; `problems` + `show_work` |
| `intake` | goal + done + evidence → draft (playbook match, DoD/checks); `commit` → `tasks::create` |
| `comments` | Comment Sicko scanner: restating comments vs decision comments |
| `formal` | `.harness/formal/<name>/` model + broken variant + config; `check` runs `tlc` on both and passes only when the model holds and the broken variant violates a property; `suggested` whole-word heuristic |
| `interrogate` | read-only review; mouth-only challenges dropped; failing evidence required |
| `correct` | `replay` / `prove_then_promote` — check must fail on bad commit, pass on good, then promote |
| `rsi` | candidates + bad/good evidence only; `adopt` via correct or owner-decision |
| `adapter_wire` | Gemini/OpenCode/Copilot via agent-hooks / agentseam |
| `bridge/` + `harness-bridge` | LoopX/OV orchestration in-tree; version matrix + HTTP/HTTPS transport external |

## Wired

- Stop gate (`hooks::stop`) refuses trailing pending decisions and keep-without-evidence.
- Stop gate requires an interrogate report when the task goal/DoD asks for interrogate/adversarial review; open findings block the stop.
- `route::drive` records each pass: fail→discard, unchanged tree→keep, changed tree→pending; continue prompt names pending decisions.
- Real CLI (`cli.rs` + `commands/poteto.rs` + `commands/loopx.rs`): intake, decision, comments, formal, interrogate, correct, rsi, loopx status|version-ok.
- Playbooks `comments.md` and `formal.md` embedded via `data.rs`.
- Smoke: `sh rust/tests/poteto_smoke.sh`

## Still open (wave 5)

- Optional: host traits so bind/push callers need no `Project`/`Task` types in the bridge crate
- Live OV container when docker is available
- Housekeeping whenever wanted: move `rust/` to repo root; delete or archive the legacy Python tree
  (not a gated cutover — Rust is already the product)

## Tests

```sh
cd rust
cargo test --lib decisions::tests -- --test-threads=1
cargo test --lib intake::tests -- --test-threads=1
cargo test --lib comments::tests -- --test-threads=1
cargo test --lib -- cli::tests::every_ commands::tests::every_
sh rust/tests/poteto_smoke.sh
```
