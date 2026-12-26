# 81 · What a second stack could save at most

**harness spends its time waiting for `git` and building regular expressions, not on being written in Rust.** Two small
changes in Rust cut a `pre-tool` hook from about 30 ms to 14 ms with the same output. What was decided from it is in
[MoonBit and Rust, section 9](../../docs/moonbit-dual-stack.md#9-built-what-moonbit-gives-and-does-not).

`results.txt` holds two rounds of `bench.py`, the three binaries taking turns, on `4f767f3`: rustc 1.100.1, four cores of a
2.30 GHz Xeon, Linux x86_64, nothing else running.

| | Binary | How it was built |
|---|---|---|
| A | as it is | `cargo build --release --locked` |
| B | shorter first waits | A with `poll-step.patch` |
| C | and no full DFA | B with `"dfa"` taken out of the `regex-automata` features in a copy of `fancy-regex` 0.14.0, through `[patch.crates-io]` |

```sh
python3 experiments/81-moonbit-ceiling/bench.py A B C
```

The shares of instructions are from `valgrind --tool=callgrind` on B, built with symbols and without LTO: the inclusive
cost of `regex_automata::meta::regex::Builder::build` is 82.6% in `report lint`, 95.4% in `hook pre-tool` and 95.1% in
`auth check`; `dfa::dense::Builder::build_from_nfa` is 58.1% and 60.7% in the last two.

**Limits.** One machine, Linux only. The CPU column counts in steps of 10 ms, so read its mean and not its decimals. The two
changes are a trial: neither is in the product, and the test suite was not run on them.
