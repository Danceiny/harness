# Architecture

harness is a command-line program and a set of plain files. There is no daemon, no database and no network
service of its own. This page explains how the parts fit and why they are built this way.

## The shape

```text
            the human                         agent tools
   chat · terminal · notify channel     Claude Code · Codex · any CLI
                 │                               │
                 │ approve / deny                │ hooks (or `harness drive`)
                 ▼                               ▼
        ┌──────────────────────────────────────────────────┐
        │                  harness (CLI)                   │
        │  brief · tasks · DoD · auth · evidence · clock   │
        │  inbox · handoff · route · memory · leases       │
        └───────────────┬──────────────────────┬───────────┘
                        │                      │
          the engineer home            the repository
            ~/.harness/                  .harness/
   identity · policy · grants         project.toml
   memory · lessons · evidence        tasks/<id>/task.json
   journal · inbox · leases           tasks/<id>/HANDOFF.md
        (this machine)               (committed and pushed)
```

Two kinds of state, deliberately apart:

- **The engineer home** is *who is working*: identity, authority, memory, evidence. It stays on the machine
  and is never committed. A different home is a different engineer.
- **The repository** holds *what is being worked on*: the project's contract, the tasks and their handoffs.
  It travels with the code, so any engineer on any machine — or a cloud runner — sees the same board.

Everything else (session state, caches, backups) is under `.harness/local/` and ignored.

## One turn, end to end

```text
session starts ─► hook session-start ─► brief: who you are · the time · task · clock · open items · memory
human speaks   ─► hook prompt        ─► message logged (M-n) · time and task line · chat approvals recorded
agent acts     ─► hook pre-tool      ─► can it be undone?  yes: silent
                                                           no:  scenario → grant? → request → human
               ─► hook post-tool     ─► progress noted
agent stops    ─► hook stop          ─► Definition of Done · untriaged messages
                                          all pass: the turn ends
                                          open:     refused, with the list ─► agent continues
                                          no progress, repeatedly: task → stalled, human notified
```

Where an agent tool has no hooks, `harness drive` runs the same loop from the outside: start the agent on the
task, check the Definition of Done when it exits, send it back with what is open.

## Modules

| Module | Responsibility |
|---|---|
| `cli`, `commands` | Argument parsing; one function per command; exit codes |
| `paths`, `config` | Where things live; the three TOML files and their defaults |
| `tasks` | Task records, states, priority, the Definition of Done and its evaluation |
| `clock` | Time modes, wait budgets, presence |
| `auth` | Policy, tripwires, requests, streaks, standing grants, self-protection |
| `evidence` | Recorded runs, retention |
| `handoff` | The handoff document and its portability check |
| `inbox` | The human's messages and their triage |
| `brief` | The session brief and the per-message line |
| `hooks` | The event handlers behind `harness hook` |
| `route` | Tiers, work orders, `delegate`, `drive` |
| `memory` | Memory files, lessons and their promotion |
| `leases` | What tasks start, and giving it back |
| `integrations`, `bootstrap`, `doctor` | Wiring agent tools; setup and init; health checks |
| `loopx`, `openviking`, `notify` | Bridges and the notify channel |
| `report`, `retro`, `journal` | Report shapes and lint; the retrospective; the append-only log |
| `toml_compat`, `util` | TOML on Python 3.9/3.10; time, text, git and file helpers |

## Decisions

Each decision below was a choice between real alternatives. The reasoning is recorded so it can be
challenged.

### Files, not a service

**Decision.** All state is files: TOML for what people edit, JSON and JSON Lines for what harness writes,
Markdown for what both read.

**Why.** An engineer's state must be inspectable, diffable, movable to another machine with `rsync`, and
still there when harness itself is broken. A daemon adds a thing that can be down; a database adds a thing
that can be corrupt and opaque. Concurrent writers are handled with file locks and atomic replace.

**Cost.** No push notifications from harness itself (the notify channel is a command you choose), and
cross-machine views are only as fresh as the last `git push`.

### Standard library only, Python 3.9+

**Decision.** No third-party dependency; `install.sh` needs `git` and a Python that most machines already
have.

**Why.** "One command to install, works for years" does not survive a dependency tree. It also keeps hook
start-up fast: a hook runs on every tool call.

**Cost.** A small TOML reader for Python 3.9 and 3.10, held to `tomllib`'s answers by the test suite.

### Two state roots

**Decision.** Authority and memory live with the engineer; tasks and handoffs live with the repository.

**Why.** If authority lived in the repository, any contributor — or any agent with write access — could grant
it. If tasks lived with the engineer, a second machine could not continue. The split is what makes "two
installations are two engineers" and "any machine can pick this up" both true.

### Reversibility is the only authorization question

**Decision.** Undoable actions are never asked about; irreversible ones are grouped into scenarios with a
scope, and a streak of approvals becomes a standing grant.

**Why.** Permission systems fail in one of two directions: people stop reading the prompts, or the agent
cannot work. Asking only about what cannot be undone makes each question worth reading; promoting a streak
removes the questions that have become ritual, at the granularity (scenario × scope × project) the human has
actually been approving.

**Cost.** Tripwires are patterns. They catch the mechanical cases and an agent acting in good faith; they are
not a sandbox. See [SECURITY.md](../SECURITY.md).

### The agent cannot approve

**Decision.** `approve`, `deny`, `grant`, `revoke` and editing the policy require a terminal or a configured
human channel, and the pre-tool hook refuses agent commands that invoke them or write the authority files.

**Why.** An approval system the approved party can operate is not one.

### Enforce at the stop, not at every step

**Decision.** The Definition of Done is enforced when the agent tries to end its turn, not after each edit.

**Why.** Checking after every edit is the over-verification the method warns against, and it interrupts
thinking. The stop is the one moment where "is this actually done?" is the right question — and the moment
agents most often get it wrong.

**Cost.** A stop hook can be re-entered forever by an agent that makes no progress; hence the stall rule,
which ends in a notification instead of a loop.

### Fail open

**Decision.** A hook that crashes, receives malformed input or meets an unknown event exits 0 and logs.

**Why.** harness runs inside someone else's tool. Breaking the agent because harness has a bug would cost
more than the bug. The error is journaled and `harness doctor` shows it.

**Cost.** A bug in the gate could let something through silently — which is why the gates have the densest
tests in the suite.

### Verification results are cached against the tree

**Decision.** A passed check is reused while the content of the working tree (outside harness's own files)
is unchanged. Failures are never cached.

**Why.** It makes `harness dod check` cheap enough to run often, which removes the incentive to skip it —
and removes the opposite failure, running a thirty-minute gate after every small edit.

### One portable hook dialect

**Decision.** Context on stdout, refusal as exit 2 with stderr, and nothing tool-specific except Claude
Code's native "ask".

**Why.** Every agent tool with hooks supports this much. One implementation, one test suite, and a new tool
needs a table of event names rather than new logic.

### Small always-loaded text

**Decision.** The contract every session carries is a dozen rules under a tested character budget; method
lives in playbooks loaded on demand.

**Why.** Instructions that are always present compete with the task for attention, and the longer they are
the less each line is followed.

### Honest integration levels

**Decision.** Every integration is labelled with what was verified, and `doctor` prints the label.

**Why.** "Supports twelve tools" is worth nothing when nine of them are an instruction file. Saying so lets
people pair the contract-level tools with `harness drive` and know where enforcement really exists.

## What harness deliberately is not

- **Not an agent or a model router.** It starts agents through their own CLIs and routes by tier name.
- **Not a sandbox.** Use the agent tool's sandbox and least-privilege credentials for isolation.
- **Not a tracker.** Tasks are local to a repository; link them to your issue tracker in the task goal.
- **Not a CI system.** It records what was run on this machine; your CI still decides what merges.
