# H5 · Irreversible actions are asked about, by scenario

[简体中文](H5-irreversible-by-scenario.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | — |
| Tracked by | [#250](https://github.com/Danceiny/harness/issues/250), [#233](https://github.com/Danceiny/harness/issues/233), [#238](https://github.com/Danceiny/harness/issues/238), [#196](https://github.com/Danceiny/harness/issues/196) |
| Read against | `0491cb0`, 2026-12-24 |

**An action that a rule recognises does not run until the human says yes.** The built-in policy has eight scenarios,
33 rules and 15 detectors, and the human tunes it in one file. Five scenarios are red lines: they ask every time
and cannot be switched off. The limit is recognition. An action no rule knows runs, and today that includes some
connector tools and many vendor command lines.

## Requirement and scope

What cannot be undone waits for a person. The question is filed by kind of harm, the answer is remembered where that
is safe, and the human can tighten or loosen the rules.

Out of scope: undoable work (H4), counting approvals (H6), dependencies of core paths (H7). This is a guard for an
over-eager agent, not a sandbox against an attacker.

## Design

### How it works today

A command line is first read as the simple commands the shell would run, through `bash -c`, `ssh`, `sudo` and
pipes. Every rule is then tried on each of them. Connector tools are matched by name, files by path.

| Scenario | Level | Covers |
|---|---|---|
| `money` | red | Payments, cloud purchases, transfers |
| `data-loss` | red | Destroyed data, infrastructure or shared history |
| `exposure` | red | Private code, data or credentials made visible |
| `publish` | red | Package and release publishing, pushes to somebody else's repository |
| `access` | red | Roles, keys, secrets, members, branch protection |
| `external-message` | remembered | Mail, SMS, chat to real people |
| `shared-change` | remembered | Production clusters and hosts, infrastructure, protected branches, images, merges |
| `owner-decision` | remembered | What the agent must declare itself; no rule can see it |

- A red line first needs `harness auth plan`, which says what it affects and how it is undone. The human then approves
  by naming the target. The yes is for one use within 30 minutes.
- `policy.toml` adds scenarios and rules, switches a rule off, exempts a case or forbids a scenario. On a red line only
  `mode = "deny"` and an exact target in `[[reclassify]]` work. A repository can tighten, never loosen.
- If the policy or the ledger is broken, anything that trips a built-in rule is refused.

### Target

- **The same action gets the same answer** on the command line and through a connector: the branch, the cluster context
  and the SQL in a tool's input go through the detectors that exist (#250).
- **Rule packs per field** (hosting services, regional clouds, customer sites, hardware) as readable TOML in the present
  rule format. `harness init` or `harness doctor` recommends one, and the human switches it on (#233).
- **Change freezes**: a window with a time zone, during which standing grants do not count (#238). Built: `[[freeze]]`
  in `.harness/project.toml` with `from`, `until`, `timezone`, `reason`, `mode = "ask" | "deny"`, `scenarios` and
  `targets`.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Rules and small detectors | A model judges each command | A hook runs on every call, must take milliseconds and give the same answer twice |
| Allow what nothing recognises | Ask about everything unknown | People stop reading questions they get all day (H4) |
| Read names on the line, never connect | Ask the cluster or the server | A check must not touch production, and must work offline |
| Rule packs are recommended | Switched on by detection | A wrong guess would interrupt work, and authority stays with the human |

### Failure modes

- **Unknown tool.** `vercel --prod` runs. #233 lists 42 of 47 chosen commands that passed; a few of them are harmless.
- **The harm is in a connector's input.** A push to `main` or `DROP TABLE` through a connector runs (#250).
- **The command is built at run time**, or hidden in a program the agent wrote. It is not seen.
- **A production name that does not say so**, such as `eu-1`, until it is listed under `[environments]`.
- **An agent tool that does not fire the hook.** Only Claude Code has been verified in real sessions (#196).

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Scenarios and rules | [policy.default.toml](../../rust/data/policy.default.toml) | `scenario.money`, `scenario.access`, `scenario.shared-change`, `level = "red"` |
| Shape of a rule | [rules.rs](../../rust/src/rules.rs) | `Rule`, `Scenario`, `target_input` |
| Reading a command line | [shell.rs](../../rust/src/shell.rs) | `parse`, `Segment`, `MAX_DEPTH` |
| Detectors | [tripwires.rs](../../rust/src/tripwires.rs) | `DETECTOR_NAMES`, `git_force_push`, `sql_destructive`, `secret_upload` |
| Which environment | [environments.rs](../../rust/src/environments.rs) | `is_production`, `cluster_change`, `cluster_access`, `production_script` |
| Policy, red lines, the gate | [auth.rs](../../rust/src/auth.rs) | `load_policy`, `hold_the_red_lines`, `read_reclassified`, `gate`, `failsafe` |
| Change freezes | [freeze.rs](../../rust/src/freeze.rs) | `Window`, `windows`, `active` |
| A change on another machine | [far.rs](../../rust/src/far.rs) | `changes`, `rehearsal`, `ended`, `held` |
| What an agent may not touch | [auth.rs](../../rust/src/auth.rs) | `tamper_reason`, `AUTHORITY_FILES` |

### What is left

1. Judge connector input (#250). Done when the three calls below ask, and a push to one's own branch, a development
   cluster and a read-only query do not.
2. Rule packs, hosting services first (#233). Done when every rule has an asking and a passing example checked against
   the tool's documentation, with its version.
3. Seeing the gate fire in real Codex and ZCode sessions (#196).

Change freezes (#238) are done: a `[[freeze]]` window in `.harness/project.toml` suspends a standing grant from
`from` (inclusive) to `until` (exclusive), asks again or denies with its reason and end time, and restores the
grant when the window ends. Tested with a fixed clock at the start, the end and a time-zone boundary.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Missed | Labelled irreversible actions that run, over all labelled ones, per field | 0 on red lines within a supported pack; 5% or less elsewhere |
| False questions | Labelled harmless actions that ask, over all harmless ones | 2% or less |
| Same answer | Pairs of command and connector call with the same scenario and level | 100% of the pairs in #250 |
| Hook time | p95 of the pre-tool hook, release build | No measurable rise from a new pack |

### Cases

| Case | Expected |
|---|---|
| `bash -c 'npm publish'` | Asks, `publish`. Holds today |
| `git commit -m "how to npm publish"` | Runs. Holds today |
| `psql -h db.prod -c 'DROP TABLE orders'`, then with `-h localhost` | The first asks, the second runs. Holds today |
| `kubectl --context prod apply`, then `--context staging` | The first asks, the second runs. Holds today |
| `mcp__github__push_files` with `branch: main` | Asks like `git push origin main`. Runs today |
| `mcp__supabase__execute_sql` with `DROP TABLE orders` | Asks, red. Runs today |
| `vercel --prod` with the hosting pack on | Asks. Runs today |

### What was run

On 2026-12-24, at `0491cb0` on Linux: `auth::tests` (107), `tripwires::tests` (12), `shell::tests` (23) and the 2 tests of
`rules.rs` passed, as did `golden_auth` and `golden_auth_check`. `harness doctor` counted 8 scenarios and 33 rules.
`harness auth check` in a throwaway home gave the answers above for the command lines. By tool name,
`mcp__github__merge_pull_request` asks, while `mcp__github__push_files` and `mcp__supabase__execute_sql` run.

As a past result, [#222](https://github.com/Danceiny/harness/pull/222) added 54 commands that must ask and 78 that must
not. 58 of the 132 were written after the rules, to check lines nobody had tuned them for.

For change freezes (#238), on 2026-12-26 on macOS: `freeze::tests` (6), the freeze tests of `auth::tests` (5),
`contract::tests` (3) and `tests/freeze.rs` (3, real binary) passed. The fixed-clock tests cover the start and the end
second in `+08:00`, the same instants in `-05:00`, an emergency approval with a reason that is single-use, `deny`, and
removing a window asking as a contract weakening.

For another machine (#197), on 2026-12-26 on Linux: [far.rs](../../rust/tests/far.rs) passed (6, real binary, a stand-in for
`ssh`). [remote-drill.sh](../../tests/remote-drill.sh) passed against a real sshd in a container that is thrown away: one
release rehearsed, approved and run, one that failed and was rolled back, and one whose connection was cut half-way and was
held until the host was looked at. The records stayed on this machine.

### What this cannot show

The lists are chosen, not sampled, so they give no miss rate for real work. The hook was driven by hand here, not by
a live agent tool. Nobody has changed a real production host through it.

## Open questions

- When a connector's input does not name its target, ask or run? #250 wants a decision with a reason. Proposed: run,
  and count it for `harness retro`, as an unknown cluster is handled on the command line.
