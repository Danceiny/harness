# Working on harness

[简体中文](AGENTS.zh-CN.md)

This repository is the harness itself. If you are an agent changing it:

- `make verify` is the gate: `scripts/rust-test.sh`, every Rust test in as many processes as there are cores (two for
  each on a Mac whose security software looks at every file): the unit tests, the golden corpus replayed through the
  real binary, and the documentation held to the binary's command line. Every part runs, whatever another part says.
  It needs a Rust toolchain (1.85 or later), `git` and `ps`, nothing else. `tests/installer.sh` runs the installer
  for real, in a home of its own (`--fast` skips the source builds).
- The product is one Rust binary (`rust/`), with the text it ships compiled in (`rust/data/`). The
  Python it was ported from is kept under `legacy/` as a reference, to compare the two: nothing builds,
  tests or installs it, and it is not the spec.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the rules of the codebase, and
  [docs/architecture.md](docs/architecture.md) for why things are the way they are.
- A Rust test builds its own scratch home (`testutil::Home`). Never point a test — or an experiment — at the
  real `~/.harness` or at real agent-tool settings: use `HARNESS_HOME=<a temporary directory>`, and never run
  `install.sh` without one.
- A failing test is a finding about the product. Fix the product.
- Documentation is tested (`rust/tests/docs.rs`): every `harness …` written in it must be on the binary's
  command line (`rust/command-line.txt`, written from the grammar) with those options, and links must resolve.
- Text loaded into every session (`rust/data/contract.md`, `rust/data/skill/SKILL.md`) has a size budget.
  Method goes into a playbook.
- If a correction applies to future contributors, update or cite the narrowest tracked guidance or
  regression test on first occurrence. Keep private conversation out of Git. See
  [how to record shared rules](docs/concepts.md#shared-rules).
- State integration levels honestly: what was run, against what.
