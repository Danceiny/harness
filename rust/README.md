# The Rust binary

`harness` as one binary: the same command-line text, the same exit codes, the same hook protocol,
the same files as the Python it was ported from — and what 0.3 adds. It is proven by its unit tests
and by a recorded corpus replayed through the real binary: 500-odd cases of argv in, stdout,
stderr and exit out.

```sh
cargo test --workspace --all-targets   # unit tests, and the golden corpus against target/debug/harness
cargo build --release                  # the binary: ../target/release/harness
```

It needs a stable Rust toolchain (1.85 or later) and nothing else; replaying the corpus also needs
`git` and `ps`. From the repository root, `make rust-test` is the same run, and `make verify` adds
the documentation test.

- [`PORTING.md`](PORTING.md) — the rules every module follows, the model (machine, engineer,
  repository), and where the port stands.
- [`tests/golden/README.md`](tests/golden/README.md) — how the corpus is replayed, accepted and
  normalized, and every difference from the old recordings that is deliberate.
