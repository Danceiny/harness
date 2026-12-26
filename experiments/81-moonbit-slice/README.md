# 81 · `report lint`, built in MoonBit

**The MoonBit program says exactly what the Rust one says, in less than half the time.** On a short draft most of the lead is
that MoonBit builds its regular expressions with the program, and Rust at every start; on a large document it is not. What follows from it is in
[MoonBit and Rust, section 9](../../docs/moonbit-dual-stack.md#9-built-what-moonbit-gives-and-does-not).

| | |
|---|---|
| `moon/` | `harness report lint` in MoonBit, with the audiences, the identifiers and the root-cause check |
| `rust-slice/` | The same command and nothing else in Rust: the product's own `report.rs` and `readers.rs`, included by path |
| `tables/` | Prints `moon/tables.mbt`: the Unicode classes and widths, from the crates the Rust binary uses |
| `diff.py` | Holds the binaries to each other: stdout, stderr and exit code |
| `run.py`, `peak.c` | Time and peak memory of a process |
| `policy.py` | The patterns of the default policy, to compile in both; prints `moon/policy.mbt`, where they are compiled ahead |
| `results.txt` | What was measured |

## Run it

The toolchain goes into a directory of its own, not into `~/.moon`. `moon` 0.1.20261218 and `moonc`
v1.0.0-rc3+59b6157b9 were used. `latest` moves, so compare the checksums:

```sh
mkdir -p "$MOON_HOME" && cd "$MOON_HOME"
curl -fO https://cli.moonbitlang.com/binaries/latest/moonbit-linux-x86_64.tar.gz
curl -fO https://cli.moonbitlang.com/cores/core-latest.tar.gz
echo "578dae6dfa7abb5d2a3e7c5072457daeacfeb0ae025623a987a576d43cc10e74  moonbit-linux-x86_64.tar.gz
29b5deb23d0deee17dfac59f71a68e74df41d5c6fc3a94a8029a50404c88c5e8  core-latest.tar.gz" | sha256sum -c
tar xzf moonbit-linux-x86_64.tar.gz && tar xzf core-latest.tar.gz -C lib
chmod +x bin/* bin/internal/* 2>/dev/null
(cd lib/core && "$MOON_HOME/bin/moon" bundle --target native)
```

Then, from this directory, with `$MOON_HOME/bin` on the path:

```sh
(cd moon && moon build --target native --release)
(cd rust-slice && cargo build --release --locked)
M=moon/_build/native/release/build/cmd/main/main.exe R=rust-slice/target/release/rust-slice
python3 diff.py ../../rust/target/release/harness $R $M
python3 run.py product=../../rust/target/release/harness rust=$R moonbit=$M
python3 -I policy.py --common --posix > policy.lst && $R patterns policy.lst "gh repo delete a/b" && $M patterns policy.lst "gh repo delete a/b"
$M policy "gh repo delete a/b"  # the same patterns, compiled with the program
python3 -I policy.py --hook > hook.lst && $R patterns hook.lst "ls -la"  # what a hook compiles
```

## What to know before trusting the numbers

- The MoonBit code was written after the Rust, with the Rust to read. A second version is usually better than a first.
- MoonBit's regular expressions know ASCII letters, digits and spaces only. `moon/text.mbt` maps a text to ASCII stand-ins
  before matching, which is where the tables come from.
- Settings, the task in hand and several files at once are left out of both slices.
- Linux x86_64 only. Nothing here was run on macOS or on ARM, and no job in CI builds it.
