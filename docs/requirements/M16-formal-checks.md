# M16 · Formal checks for concurrency and state machines

[简体中文](M16-formal-checks.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.4 |
| Tracked by | [#264](https://github.com/Danceiny/harness/issues/264) |
| Read against | `0491cb0`, 2026-12-24 |

**harness can run the TLA+ model checker, but its starting file does not parse and an empty model passes.** The file
`harness formal init` writes is refused by TLC for every name except `spec`. A model with no property to check
comes back green. The plan is to fix the starting file, and to accept a green run only when a deliberately broken
variant was seen to fail.

## Requirement and scope

Work on retries, locks, delivery guarantees or state machines can carry a model check that tries every interleaving,
where tests try a few. It is off unless a project or a task asks for it.

Out of scope: proving that the code matches the model, other provers, and shipping TLC inside harness.

## Design

### How it works today

- `harness formal init` writes a model, a configuration and a README under `.harness/formal/<name>/`.
- `harness formal check` runs `tlc` from PATH and returns its exit code. With no `tlc` it says so and exits 1. Naming the
  tool in `.harness/tools.toml` lets `harness doctor` report it, but does not put it on PATH.
- `harness intake` prints a suggestion when the goal contains a word such as "retry" or "race". It looks for letters, so
  "trace view" triggers it too.
- The playbook asks for a broken variant first. Nothing checks that there was one.
- No gate knows about formal checks. A project can add the command as a `[[dod.item]]` with `when` globs.

### Target

```toml
[[dod.item]]
id = "delivery-model"
text = "The delivery model holds"
run = "harness formal check delivery"
when = ["src/queue/**"]
```

1. The starting file is a small model that parses, has one property, and comes with a broken variant beside it.
2. `harness formal check` runs both. It passes when the real model holds and the broken one violates its property. A
   parse error in the broken one is not a violation.
3. A model with no invariant and no temporal property is refused with a sentence that says so.
4. The suggestion matches whole words.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Use TLC as it is | Write a checker | It exists, is maintained, and is what the published material describes |
| Attach it through the project's own checks | A new gate in the kernel | `when` globs already choose the changes it applies to |
| Keep the broken variant as a file | Trust a sentence that it was tried | It runs again every time, so a weakened property shows |
| Off by default | Require it when the goal says "retry" | A word in a goal is a poor reason to block a task |

### Failure modes

- **The model is right and the code is not.** The check cannot see that. The report says which model held, never
  that the code is verified.
- **The state space is too large.** The run hits its time limit and counts as failed. The model gets smaller
  constants, and the README says which.
- **TLC is missing on a colleague's machine.** The item fails with a message that names the tool. It does not pass
  silently.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Starting file, run, word list | [formal.rs](../../rust/src/formal.rs) | `init`, `check`, `suggested`, `find_tlc` |
| Commands | [poteto.rs](../../rust/src/commands/poteto.rs) | `cmd_formal_init`, `cmd_formal_check` |
| Suggestion at intake | [intake.rs](../../rust/src/intake.rs) | `crate::formal::suggested` |
| Method | [formal.md](../../rust/data/playbooks/formal.md) | `Break it once.` |

### What is left

1. Fix the starting file. TLC needs the module name to equal the file name, and a name with a hyphen is not legal.
   Done when a fresh model runs under a real TLC for the name `retry-queue`.
2. The broken variant and the refusal of an empty model. Done when the cases below pass.
3. Whole-word matching. Done when "trace view" gives no suggestion and "race condition" does.
4. Try it on one real state machine of harness, for instance the states of an authorization request. Done when a model
   and its broken variant are in the repository and run in a job that has TLC.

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
| `harness formal init retry-queue`, then check | Parses (today a parse error) |
| The model delivers at most once | Pass |
| The same model allows a second delivery | Fail, naming the property (works today) |
| A model whose state never changes and that has no property | Refused (today exit 0) |
| Negative: the goal "fix the trace view" | No suggestion (today there is one) |

### What was run

On 2026-12-24 at `0491cb0`, on Linux, the three unit tests of `formal` passed. None of them starts TLC.

The built binary was then run with TLC 2.19 in a scratch repository:

- the file written for `retry-queue` gave a parse error, exit 150;
- the untouched file written for `spec` passed, exit 0, with nothing to check;
- a small at-most-once model passed, exit 0. With a wrong bound it failed with "Invariant AtMostOnce is violated",
  exit 12.

### What this cannot show

No real task has used a model yet, so there is no sign of how many faults it finds or what it costs. The three models
above are toys.

## Open questions

- Which job carries TLC in CI? It needs Java. Proposed: a separate job that runs only when a model changes, so that
  `make verify` keeps its short list of needs.
