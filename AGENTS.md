# Working on harness

This repository is the harness itself. If you are an agent changing it:

- `make verify` is the gate: it byte-compiles and runs the whole suite. Standard library only; Python 3.9+.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the rules of the codebase, and
  [docs/architecture.md](docs/architecture.md) for why things are the way they are.
- Tests live in `tests/`, one file per module or surface; `tests/support.py` gives every test a throwaway
  engineer home and repository. Never point a test — or an experiment — at the real `~/.harness` or at real
  agent-tool settings: use `HARNESS_HOME=<a temporary directory>`.
- A failing test is a finding about the product. Fix the product.
- Documentation is tested (`tests/test_docs.py`): commands written in it must exist, links must resolve.
- Text loaded into every session (`src/harness/data/contract.md`, `src/harness/data/skill/SKILL.md`) has a
  size budget. Method goes into a playbook.
- State integration levels honestly: what was run, against what.
