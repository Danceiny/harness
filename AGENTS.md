# Working on harness

This repository is the harness itself. If you are an agent changing it:

- `make verify` is the gate: the Rust binary's own tests (`cargo test --workspace --all-targets` — the unit
  tests, then the golden corpus replayed through the real binary), then the documentation test. It needs a
  Rust toolchain (1.85 or later), `git`, `ps`, and Python 3.9+ for that one test.
- The Python tree in `src/harness/` is historical; the product is `rust/`. Its own suite is `make test`, apart
  from the gate.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the rules of the codebase, and
  [docs/architecture.md](docs/architecture.md) for why things are the way they are.
- The historical tests live in `tests/`, one file per module or surface; `tests/support.py` gives every test a
  throwaway engineer home and repository, and a Rust test builds its own (`testutil::Home`). Never point a test — or an experiment — at the real `~/.harness` or at real
  agent-tool settings: use `HARNESS_HOME=<a temporary directory>`.
- A failing test is a finding about the product. Fix the product.
- Documentation is tested (`tests/test_docs.py`): every `harness …` written in it must be on the Rust command
  line (`rust/command-line.txt`, written from the grammar) with those options, and links must resolve.
- Text loaded into every session (`src/harness/data/contract.md`, `src/harness/data/skill/SKILL.md`) has a
  size budget. Method goes into a playbook.
- State integration levels honestly: what was run, against what.
