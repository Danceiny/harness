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
- `route::drive` records each pass: fail→discard, unchanged tree→keep, changed tree→pending.

## Not in this lane yet

- CLI verbs (`harness intake`, `decision`, `comments`, `formal`, `interrogate`, `correct`) — blocked on 0.2 `cli`/`commands`
- Playbook pages for comments/formal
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
