# Porting lane: poteto gaps (parallel to 0.2)

Status: library modules started on branch `rust/poteto-gaps` from tip `336f6b7`. The 0.2 working tree stays untouched. CLI wiring waits until the command surface on 0.2 lands.

## Spec

Plain-language table in `docs/design-brief.md` under **Poteto gaps**. Cursor support is out of scope.

## Built

| Module | Role |
|---|---|
| `decisions` | `decisions.tsv` beside the task; keep/discard/pending; `problems` + `show_work` |
| `intake` | goal + done + evidence → draft (playbook match, DoD/checks); `commit` → `tasks::create` |
| `comments` | Comment Sicko scanner: restating comments vs decision comments |
| `formal` | `.harness/formal/<name>/` skeleton; `check` calls `tlc` when present; `suggested` heuristic |

## Not in this lane yet

- CLI verbs (`harness intake`, `decision`, `comments`, `formal`) — blocked on 0.2 `cli`/`commands`
- Wiring `decisions::problems` into the stop gate and `drive` loop
- `interrogate` and `correct --prove` (0.4; may share replay with `evolve` once that lands on 0.2)
- Playbook pages for comments/formal

## Tests

```sh
cd rust
cargo test --lib 'decisions::|intake::|comments::|formal::' -- --test-threads=1
```
