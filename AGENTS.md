# Working on harness

[简体中文](AGENTS.zh-CN.md)

This repository is the harness itself. If you are an agent changing it:

- `make verify` runs every Rust test through `scripts/rust-test.sh`. By default it runs one test group per
  core, capped at eight groups on Macs with active Endpoint Security extensions. This includes unit tests,
  the golden corpus replayed through the real binary and documentation checked against the binary's
  command line. Every part runs, whatever another part says.
  It needs a Rust toolchain (1.85 or later), `git` and `ps`, nothing else. `tests/installer.sh` runs the installer
  for real, in a home of its own (`--fast` skips the source builds).
- A docs-only change (Markdown and `docs/`) is verified with `harness verify`, which runs only the declared
  `docs` part (`make docs-check`) once a pass stands for this checkout; it says which part ran and why. The first
  run in a fresh worktree is the whole gate, and mixed Rust changes, unknown paths, a pending contract change or
  `--whole` always run `make verify`. Do not pre-compile every test target first. `harness verify --part docs`
  and `make docs-check` are development checks only: they never count toward `harness done`. See
  [CONTRIBUTING.md](CONTRIBUTING.md#verifying-a-docs-only-change).
- The product is one Rust binary (`rust/`), with the text it ships compiled in (`rust/data/`). The
  Python it was ported from is kept under `legacy/` as a reference, to compare the two: nothing builds,
  tests or installs it, and it is not the spec.
- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the rules of the codebase, and
  [docs/architecture.md](docs/architecture.md) for why things are the way they are.
- A Rust test builds its own scratch home (`testutil::Home`). Never point a test — or an experiment — at the
  real `~/.harness` or at real agent-tool settings: use `HARNESS_HOME=<a temporary directory>`, and never run
  `install.sh` without one — nor with that alone, which moves the engineer home and nothing else. The agent
  tools are wired under `HOME`, so an install still writes the real `~/.claude`, and taking harness back out
  is the human's to do, not an agent's. Run the installer through `tests/installer.sh`, which moves both.
  A session that runs its `harness` commands with `HARNESS_HOME=<temp>` and `HARNESS_SESSION` set points the
  stop hook at that home through `.harness/local/gate-home/<session>.json` in the checkout (never committed,
  `local/` is ignored) plus a binding inside the home; the hook, which has no `HARNESS_HOME`, reads that home
  while the binding agrees and it is not the default `~/.harness`, the checkout or its git directory, and a
  negative answer names the home it read (`docs/configuration.md#the-stop-gate-and-a-sessions-own-home`).
- A failing test is a finding about the product. Fix the product.
- Documentation is tested (`rust/tests/docs.rs`): every `harness …` written in it must be on the binary's
  command line (`rust/command-line.txt`, written from the grammar) with those options, and links must resolve.
- Text loaded into every session (`rust/data/contract.md`, `rust/data/skill/SKILL.md`) has a size budget.
  Method goes into a playbook.
- If a correction applies to future contributors, update or cite the narrowest tracked guidance or
  regression test on first occurrence. Keep private conversation out of Git. See
  [how to record shared rules](docs/concepts.md#shared-rules).
- Build everyday assistance into the ordinary workflow by default. Test a fresh home with no setup,
  extra command or manual reporting step. Include local outcome counts and exercise the existing
  consent-aware aggregate reporting path. Keep manual controls for corrections and exceptional cases.
- State integration levels honestly: what was run, against what.
