# The Rust binary

`harness` is one binary. Everything it ships is compiled in (`data/`): the policy, the contract, the
skill, the playbooks, the templates. It is proven by its unit tests, by a recorded corpus replayed
through the real binary (500-odd cases of argv in, stdout, stderr and exit out), and by the
documentation held to its command line (`tests/docs.rs`). The Python it was ported from is kept under
`../legacy/` as a reference, to compare the two; nothing uses it.

```sh
sh ../scripts/rust-test.sh   # every test, one process per core: unit tests, the golden corpus and the documentation, against the debug binary
cargo build --release                  # the binary: ../target/release/harness (target-dir is ../target)
```

It needs a stable Rust toolchain (1.85 or later) and nothing else; replaying the corpus also needs
`git` and `ps`. From the repository root, `make verify` is the same run. `../install.sh --in-place`
links the build as `harness`; a release is built for every tag by `../.github/workflows/release.yml`
and installed by `../install.sh`.

- [`PORTING.md`](PORTING.md) — the rules every module follows, the model (machine, engineer,
  repository), and where the port stands.
- [`tests/golden/README.md`](tests/golden/README.md) — how the corpus is replayed, accepted and
  normalized, and every difference from the old recordings that is deliberate.
- [`../install.sh`](../install.sh) — the installer: a release downloaded and verified, a build from
  source, and the agent tools wired; `../tests/installer.sh` runs it for real.
