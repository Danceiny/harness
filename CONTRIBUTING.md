# Contributing

Thank you for helping. harness is small on purpose; the bar for a change is that it makes an engineer more
reliable without making harness harder to trust.

## Getting set up

```sh
git clone https://github.com/Danceiny/harness.git && cd harness
make verify            # the Rust binary's tests and the documentation test: a Rust toolchain and Python 3.9+
./bin/harness doctor   # run it from the checkout
```

Python 3.9 or newer. To try a change against your own agent tools without touching your real setup, give it a
throwaway home:

```sh
export HARNESS_HOME="$(mktemp -d)" && ./bin/harness setup --name Test
```

## The rules of the codebase

1. **Standard library only.** No runtime dependency, no build step. It has to install with one command and
   keep working for years.
2. **Python 3.9 compatible.** `from __future__ import annotations`; no `match`, no `tomllib` without the
   fallback in `toml_compat`.
3. **Every behaviour has a test.** Tests run in a throwaway home and a throwaway repository
   (`tests/support.py`); none may touch the real `~/.harness`, the real agent-tool settings or the network.
4. **A test that fails is telling you about the product.** Fix the product; do not weaken the test.
5. **Hooks fail open and stay fast.** A hook runs on every tool call, inside someone else's tool.
6. **Never replace a file harness did not write.** Merge, mark, back up, and restore exactly on removal.
7. **Say what was verified.** An integration states its level; documentation says how it was checked. Do not
   write "supports X" for something nobody ran.
8. **Text that is always loaded has a budget.** The contract and the skill are tested for size; put method
   in a playbook.
9. **No new entity without a proven need.** A new file, key, command or state has to answer: which real
   problem does it solve, and why can what exists not do it?

## Documentation is tested

`tests/test_docs.py` checks that every `harness …` command written in the documentation is on the Rust
command line (`rust/command-line.txt`, written from the grammar by `cargo test --lib write_the_file --
--ignored`) with those options, that links between documents resolve, and that shipped text contains no
machine-specific paths. If you rename a command, the suite tells you where it is mentioned.

## Making a change

- Open an issue first for anything that changes behaviour people rely on.
- One change per pull request, with the reason in the description: what was wrong, what is true now, how you
  know.
- `make verify` must pass; CI runs it on Linux. The historical Python tree keeps its own suite, `make test`,
  which CI runs on Linux with Python 3.9 through 3.15.
- Add a line to `CHANGELOG.md` under "Unreleased".

## Adding an integration

See [docs/integrations.md](docs/integrations.md#adding-a-tool). Start at the level you can prove.

## Adding a playbook

One page, written as instructions, with `name`, `title` and `load_when` in the front matter, naming at least
one harness command that puts it into practice. See [docs/methodology.md](docs/methodology.md#writing-your-own).

## Conduct

Be kind, be specific, assume good faith. See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
