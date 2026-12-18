# The Rust binary

`harness` as one binary, ported from the Python in `src/harness/` with the Python as the oracle:
the same command-line text, the same exit codes, the same hook protocol, the same files. It
serves every command 0.1 had — and what 0.3 adds — and is proven against the Python by replaying
a recorded corpus through the real binary.

```sh
cargo test --all-targets      # unit tests, and the golden corpus against target/debug/harness
cargo build --release         # the binary: ../target/release/harness
```

It needs a stable Rust toolchain (1.85 or later) and nothing else; replaying the corpus also needs
`git` and `ps`. To record the corpus again against the Python of tag `python-v0.1`, or on a machine
other than the one it was recorded on, run `make rust-test` from the repository root: it records
first and then replays.

- [`PORTING.md`](PORTING.md) — the rules every module follows, the model (machine, engineer,
  repository), and where the port stands.
- [`tests/golden/README.md`](tests/golden/README.md) — how the corpus is recorded, replayed and
  normalized, and every difference from the Python that is deliberate.
