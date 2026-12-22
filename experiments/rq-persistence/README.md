# Correction retention across a handoff

The [primary protocol](protocol.md) compares plain instructions, an engineering contract, a persistent ledger and a ledger with regression feedback. The [secondary protocol](secondary.md) starts from an obsolete branch. These experiments run outside the installed binary.

## What changes between arms

Each arm maintains a separate Rust source snapshot. A receives the current source and messages. B adds the frozen engineer contract. C records numbered requirements in a local ledger and replays them after the fourth-turn handoff. D checks earlier public cases, returns up to four mismatches to the model and rolls back a second failure. Each arm gets at most one retry per turn. A compiler or output-format error consumes that same allowance.

Requirements are supplied explicitly. This does not test automatic detection of rhetorical questions. Each model request is a fresh process. Earlier source survives the handoff even when the conversation does not. A requirement that remains visible in working code may therefore be easy to preserve.

## Reproduction

The fixtures are extracts of `rust/src/brief.rs` and `rust/src/hooks.rs` at the commit named in `revision`. The adapter replaces the external approval store with a vector. The hook parser consumes JSON. The test runner targets macOS with Rust, Python 3.10 or later, Claude CLI and the system sandbox utility. From the Rust directory build the test dependencies with `cargo test --lib --no-run`. Use a fresh target directory if the build contains multiple serde_json artifacts. Set `DEPS` to the resulting debug/deps directory if using a custom target location.

From this directory, `python3 -m unittest -q` checks the original failure sets, restart behavior, rejection, rollback and accounting offline. `python3 freeze.py` records the input hashes. Use a fresh checkout and isolated account for model runs. The following commands send only benchmark inputs to the model provider and consume quota. The compiler and local process restrictions do not constitute a general-purpose sandbox for arbitrary code.

1. Run `python3 run.py` for the primary experiment. Set `RQ_WORKERS` to control concurrency. The default is eight. Reuse existing logs only to resume the same run.
2. Use `python3 score.py` to validate the call records and build the two score CSVs.
3. Run `python3 handoff.py` and then `python3 secondary_score.py` to measure recovery starting from the second revision. The history lookup costs a model call and does not reduce the repair budget.
4. Run `python3 combinations.py` for independent input combinations. Run `python3 repository_gate.py` to check D against the six-ID scenario from the upstream long-handoff test. The optional `--repair` makes one extra paid attempt for each affected D artifact. It includes an explicit diagnosis, so its outcome must be reported separately.

The ledger is append-only in this experiment. It assumes one writer and one workload per directory. New requirements are cumulative. A production integration would need a policy for changing or superseding requirements.

## Scoring

The first five changes have at least one follow-up. Retention requires passing at introduction and at every later stage. Report the eligible denominator as well as the conditional rate. Final resolution requires the last submitted version to satisfy all frozen checks. The secondary and upstream probes remain separate because they were designed after the primary test was frozen.

Token cost includes input, cache creation, cache reads and output on every recorded attempt. Check for missing transport usage and provider errors separately. The runner uses the Haiku alias and the scorer checks the reported model identifier. Review the identifier before rerunning on a newer model. Task repetitions share the same two code paths and must not be counted as independent projects.
