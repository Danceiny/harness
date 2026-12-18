# Porting the kernel to Rust

`harness` is being ported from Python (v0.1, tag `python-v0.1`, `src/harness/*.py`) to one Rust binary
(`rust/src/*.rs`). The port is **behaviour-identical on the wire**: the same command-line text, the same
exit codes, the same hook protocol, the same files in the same formats. New features wait until parity is
shown; the Python implementation stays beside the Rust one as the **oracle** for differential tests until
the cutover.

Why Rust: the hooks run on every tool call of every agent session, for years. Measured on one machine,
the same minimal hook takes 3.9 ms in Rust, 6.0 ms in Go, 15.6 ms on Bun and 77–132 ms in the Python
kernel as it was; the binary is 1.5 MB and needs no interpreter.

## Layout while the port is in progress

| Where | What |
|---|---|
| `rust/Cargo.toml`, `rust/src/` | the Rust crate (`harness` library + binary) |
| `rust/PORTING.md` | this file: the rules every module follows |
| `rust/tests/` | integration tests, including the golden corpus recorded from Python |
| `src/harness/` (Python) | the oracle. Do not change its behaviour. |
| `tests/` (Python) | the specification: each test is a sentence about what harness does |
| `data` | embedded into the binary through `rust/src/data.rs` |

At the cutover the crate moves to the repository root and the Python code is retired.

## Ground rules

1. **The Python source is the specification.** Read the whole module before writing. Where the Python is
   unclear, the tests say what was meant. Where a message is shown to a person or an agent, keep the
   wording byte for byte: the golden corpus compares it.
2. **Typed values, not maps.** A record with known fields (a task, a lease, an evidence record, an
   authorization decision) is a struct with `#[serde(default)]` on every field the Python treats as
   optional, and `#[serde(flatten)] rest: serde_json::Map` when a newer harness might add fields. Keep
   timestamps as the ISO strings the files carry and parse them (`util::parse_iso`) where a computation
   needs them; never reformat a value that is only passed through.
3. **Files.** Read JSON with `util::read_json`, write with `util::write_json` (pretty, keys in the order
   given). Append logs with `util::append_jsonl`. Mutate a shared file under `util::update_json` or
   `util::locked`. Atomic replace only: a reader never sees half a file.
4. **Errors.** `util::HarnessError` (exit 1) for what a person must fix; `HarnessError::refused` (exit
   4) for "only the human may do this"; `EXIT_ASK` (3) where authorization needs a yes. Messages say
   what happened and what to do next, as the Python ones do. No `unwrap()` on I/O, environment or user
   input in library code; `expect` is for compiled-in invariants only (a static regex, an integer parse
   of a value just validated).
5. **Time.** Always `util::now()`; it honours `HARNESS_NOW`, which the tests pin. Durations and deadlines
   through `util::parse_duration`, `util::parse_when`, `util::human_delta`.
6. **Regular expressions.** Rule patterns come from people and use PCRE habits (`(?=…)`, `(?!…)`, `(?i)`):
   compile them with `fancy_regex`. Patterns that are harness's own use `regex`.
7. **Dependencies.** Only what `Cargo.toml` already lists. Adding one needs a reason written here: the
   binary stays small and its supply chain short.
8. **Tests.** Port the Python tests that exercise the module as `#[cfg(test)]` tests in the same file.
   A test that sets an environment variable holds `testutil::Env` (the environment is process-wide);
   `testutil::Home` gives a scratch engineer home, `testutil::repository` a scratch git repository. Tests
   never touch the real `~/.harness`, the real agent settings, or the network. Nothing a test starts may
   outlive it.
9. **Style.** Match the Python doc comments' voice: short, plain, saying *why*. A function's Rust name is
   its Python name (`snake_case`); keep the module's public functions public and the rest private. Use
   `bail!("…")` to return an error. Comments explain a decision, never restate the code.
10. **Ownership.** Each module belongs to one porting lane. Do not edit a module that is not yours; if
    you need something from it that is not there yet, say so in your report instead of changing it. Do
    not commit; the lead commits.

## Building and testing

```sh
export PATH=/Users/bytedance/work/hotel-be/.worktrees/harness/bin:$PATH   # cargo wrapper: toolchain + cargo home
cd rust
cargo test --lib <module>        # the narrowest filter that covers your change
cargo test                       # everything, before you report
cargo build --release            # the binary: ../target/release/harness
```

The build directory is shared by every lane: builds queue on cargo's lock, so run the narrowest test
filter you can and avoid `cargo clean`. `rustfmt` is on the same PATH: run it on the files you own.

## Waves and ownership

| Wave | Lane | Modules | State |
|---|---|---|---|
| 0 | lead | `util`, `paths`, `config`, `rules`, `data`, `journal` | done |
| 1 | shell | `shell`, `tripwires` | |
| 1 | state | `inbox`, `clock` | |
| 1 | environment | `evidence`, `leases`, `lineage` | |
| 1 | memory | `memory`, `report`, `retro` | |
| 1 | golden | `tests/golden/**`, `tests/golden.rs` | |
| 2 | tasks | `tasks`, `handoff` | |
| 2 | auth | `auth`, `contract`, `notify` | |
| 3 | hooks | `hooks`, `brief` | |
| 3 | orchestration | `route`, `loopx`, `openviking` | |
| 3 | setup | `bootstrap`, `integrations`, `doctor` | |
| 4 | cli | `cli`, `commands` | |
| 5 | lead | golden run, cutover, docs | |

## Notes for later waves

### ZCode's hook contract (verified against `zcode.cjs` on 2026-12-18)

ZCode speaks the Claude Code dialect with three differences the `integrations` and `hooks` lanes must honour:

- **Seven events, no more**: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`,
  `PostToolUse`, `PostToolUseFailure`, `Stop`. There is no `PreCompact`, `SubagentStop`, `SessionEnd` or
  `Notification`; a hook file naming one is dropped.
- **Output is JSON with a strict schema** — an unknown key fails validation and the hook's effect is
  discarded. Plain text on stdout (the text dialect the other tools take) does not work. Accepted:
  - top level: `additionalContext`, `continue`, `decision` (`approve` | `block`), `reason`,
    `systemMessage`, `hookSpecificOutput`;
  - `hookSpecificOutput` by `hookEventName`: `PreToolUse` takes `permissionDecision`
    (`allow` | `ask` | `deny`), `permissionDecisionReason`, `updatedInput`, `additionalContext`; the
    other events take `additionalContext`.
  So: context is `{"additionalContext": "…"}`, a refusal before a tool is
  `{"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": "…"}}`,
  and a refused stop is `{"decision": "block", "reason": "…"}`.
- **A stop can be refused at most three times per turn.** The stop gate's stall rule (three refusals
  without progress, ten against the same gaps) must cap at three here and then say so in the third
  refusal. The integration level is "enforced, up to three refusals".
- **Where it is configured**: the `hooks` key of `~/.zcode/cli/config.json` (or the workspace's
  `.zcode/config.json`), shaped `{"enabled": true, "events": {"<Event>": [{"matcher"?, "hooks": […]}]}}`;
  configuration-file hooks are **off until `hooks.enabled` is true**. A hook is
  `{"type": "process", "command": "<harness>", "args": ["hook", "pre-tool", "--agent", "zcode"], "timeoutMs": …}`
  (`process` runs without a shell; `timeout` on a `command` hook is in seconds). Hooks always run inline.
- **A ZCode session is not marked `CLAUDECODE`.** Its environment carries `ZCODE_SESSION_ID`,
  `ZCODE_PROJECT_DIR`, `ZCODE_ENV`, and the Claude-compatible `CLAUDE_SESSION_ID`,
  `CLAUDE_CODE_SESSION_ID`, `CLAUDE_PROJECT_DIR`. `auth::agent_origin` must recognise the `ZCODE_*`
  markers, or an agent's own shell is taken for the human's and the self-approval guard never fires.
