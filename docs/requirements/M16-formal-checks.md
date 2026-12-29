# M16 · Formal checks for concurrency and state machines

[简体中文](M16-formal-checks.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.4 |
| Tracked by | [#264](https://github.com/Danceiny/harness/issues/264) |
| Read against | `0491cb0`, 2026-12-24; closed on `rsi/264-formal-checks`, 2026-12-27 |

**A green formal check now means something.** `harness formal init` writes a model whose module name matches its
file name for any legal name, a broken variant that must violate the property, and a configuration. `harness formal
check` refuses a configuration with no invariant or property, treats a parse error as a failure, and passes only
when the model holds and the broken variant violates a property. The suggestion matches whole words, and a real state
machine of harness runs under TLC in its own CI job.

## Requirement and scope

Work on retries, locks, delivery guarantees or state machines can carry a model check that tries every interleaving,
where tests try a few. It is off unless a project or a task asks for it.

Out of scope: proving that the code matches the model, other provers, and shipping TLC inside harness.

## Design

### How it works

- `harness formal init <name>` writes, under `.harness/formal/<name>/`:
  - `<module>.tla`, a small model with one invariant `Bound`; `<module>` is the slug with `-` replaced by `_`, and
    prefixed `m_` when it starts with a digit or is a TLA+ keyword, keeping the module identifier conventional
    (`retry-queue` → `retry_queue`, `9lives` → `m_9lives`, `module` → `m_module`); the module name always equals
    the file stem, which TLC requires;
  - `<module>_broken.tla`, the same model with a `Next` that reaches `x = 3` and violates `Bound`;
  - `<module>.cfg`, naming `SPECIFICATION Spec` and `INVARIANT Bound`;
  - `README.md` with the files and how to run them.
- `harness formal check <name>` reads the config, refuses it when no `INVARIANT`/`INVARIANTS`/`PROPERTY`/`PROPERTIES`
  names anything (comments are ignored), and refuses a directory with no broken variant. It then runs `tlc` twice,
  once on the model and once on the broken variant, each with its own temporary `-metadir` so nothing is written into
  the repository. A model passes only when its run exits 0 with no error and the broken variant exits with a property
  violation (TLC exits 10–14, or its output says a property was violated or a deadlock was reached). Exit 150/151 or a
  parse/semantic message is a parse error: it fails the check and is never read as a violation. A missing `tlc` is
  named and exits 1; it never passes silently.
- A spec from before this change (`spec.tla`, `spec.cfg`, `spec_broken.tla`) is still found when the named file does
  not exist, so old directories keep working once their broken variant is added.
- `harness intake` prints a suggestion when the goal or DoD contains one of the trigger words as a whole word
  (`race` does not match `trace`, `retrying` does not match `retry`; `state machine`, `exactly-once` and
  `distributed lock` match as the phrases they are).
- The repository carries one real state machine of harness under `.harness/formal/authorization-request/`: the states
  of an authorization request (`needs-plan`, `pending`, `approved`, `denied`, `used`, `withdrawn`, `expired`,
  `unconfirmed`) with `TypeOK` and `AtMostOnce` (`spent <= 1`). Its broken variant lets `Spend` fire from `used`, so
  `AtMostOnce` fails.
- The CI job `formal` in `.github/workflows/ci.yml` downloads a pinned `tla2tools.jar` (v1.7.4, SHA-256 checked),
  exposes a `tlc` wrapper on PATH, and runs `harness formal check authorization-request` on the committed model.
- The playbook asks for the broken variant to stay in the directory, not to be restored after one look.

### Target

```toml
[[dod.item]]
id = "delivery-model"
text = "The delivery model holds"
run = "harness formal check delivery"
when = ["src/queue/**"]
```

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Use TLC as it is | Write a checker | It exists, is maintained, and is what the published material describes |
| Attach it through the project's own checks | A new gate in the kernel | `when` globs already choose the changes it applies to |
| Keep the broken variant as a file | Trust a sentence that it was tried | It runs again every time, so a weakened property shows |
| Treat a parse error as failure, never as a violation | Read any non-zero exit as a caught fault | A broken variant that does not parse proves nothing about the property |
| Refuse a config with no property | Let TLC report success on an empty check | An empty model passing is exactly the false green this issue removed |
| Match whole words | Substring search | `trace` is not `race` |
| Off by default | Require it when the goal says "retry" | A word in a goal is a poor reason to block a task |

### Failure modes

- **The model is right and the code is not.** The check cannot see that. The report says which model held, never
  that the code is verified.
- **The state space is too large.** One TLC run is bounded at 300 seconds; a timeout exits 127 and counts as failed.
  The model gets smaller constants, and the README says which.
- **TLC is missing on a colleague's machine.** The check fails with a message that names the tool. It does not pass
  silently.
- **The broken variant is weakened along with the model.** The check still passes, but the variant is a file in the
  diff and a reviewer can see it; the broken variant is meant to stay small and fixed.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Starting files, config check, run, verdict, word list | [formal.rs](../../rust/src/formal.rs) | `init`, `check`, `module_name`, `cfg_properties`, `suggested`, `find_tlc`, `classify`, `judge` |
| Commands | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_formal_init`, `cmd_formal_check` |
| Suggestion at intake | [intake.rs](../../rust/src/intake.rs) | `crate::formal::suggested` |
| Real state machine and its broken variant | [authorization_request.tla](../../.harness/formal/authorization-request/authorization_request.tla) | `AtMostOnce`, `TypeOK` |
| CI job with real TLC | [ci.yml](../../.github/workflows/ci.yml) | `formal` |
| Method | [formal.md](../../rust/data/playbooks/formal.md) | `Keep the broken variant.` |
| End-to-end tests with a fake `tlc` | [tests/formal.rs](../../rust/tests/formal.rs) | `check_passes_when_the_model_holds_and_the_broken_variant_violates` |

### What is left

Nothing for #264's acceptance. The remaining limit is that no task outside this repository has yet used a model
through a `[[dod.item]]`.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Green runs that mean something | Passing checks whose broken variant failed on its property, over all passing checks | 100% |
| Seeded faults found | Known interleaving faults the model catches, over faults seeded | 4 of 5 or better |
| Wasted suggestions | Suggestions on tasks without concurrency, over all suggestions | 20% or less |

### Cases

| Case | Expected |
|---|---|
| `harness formal init retry-queue`, then check | Parses and passes with the broken variant violating `Bound` |
| `harness formal init 9lives` / `module` / `payment-client` | Module name matches the file (`m_9lives`, `m_module`, `payment_client`) and passes |
| The model delivers at most once | Pass |
| The same model allows a second delivery | Fail, naming the property |
| A model whose config names no invariant or property | Refused before TLC runs (exit 1) |
| A broken variant with a parse error | Fail: a parse error is not a property violation |
| A model that violates its own property | Fail |
| A broken variant that passes | Fail: the property catches nothing |
| Negative: the goal "fix the trace view" | No suggestion |
| Positive: the goal "fix a race condition" | Suggestion |

### What was run

On 2026-12-27 on macOS (arm64, Java 8), with the built binary and TLC 2.19 from `tla2tools.jar` v1.7.4 (SHA-256
`936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88`):

- `harness formal init retry-queue`, `9lives`, `module`, `payment-client`, then `harness formal check` on each: exit
  0; the model held and the broken variant exited 12 with `Invariant Bound is violated`.
- `harness formal check authorization-request` on the committed model: exit 0; `authorization_request.tla` held (8
  distinct states) and `authorization_request_broken.tla` exited 12 with `Invariant AtMostOnce is violated`.
- A config naming no property: refused, exit 1, before TLC ran. A broken variant edited to have a syntax error: exit 1
  with "a parse error is not a property violation".
- `harness intake "Fix the trace view"` gave no formal suggestion; `harness intake "Fix the race condition"` did.
- The unit tests of `formal` (11) and the end-to-end tests in `rust/tests/formal.rs` (7, with a fake `tlc`) passed.

On 2026-12-27 the `formal` CI job ran on GitHub Actions (run 52186710062): it downloaded and checksum-verified
tla2tools.jar v1.7.4, then `harness formal check authorization-request` exited 0 (`authorization_request.tla` held,
`authorization_request_broken.tla` exit 12) and a fresh `formal init retry-queue` / `formal check retry-queue` exited 0.

### What this cannot show

No task outside this repository has used a model yet, and the models are small (8 distinct states for the authorization
request, 3 for the generated skeleton).

## Open questions

- None open for M16. Whether the `formal` CI job should run on every change or only when `.harness/formal/**` or
  `rust/src/formal.rs` changes is a cost choice; it is cheap enough today to run on every pull request.
