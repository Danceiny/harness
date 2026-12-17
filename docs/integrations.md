# Integrations

harness is not an agent. It is the layer around whichever agent you run. How tightly it can hold an agent
depends on what that agent tool exposes, so every integration carries a **level**, and the level says
exactly what you get.

| Level | Meaning |
|---|---|
| `enforced` | Hooks installed and exercised end to end against the real tool |
| `documented` | Hooks installed from the tool's published contract; not exercised end to end here |
| `experimental` | A plausible route that nobody has verified |
| `contract` | Instructions and a skill only; nothing enforces them — pair with `harness drive` |
| `bridge` | State is exchanged through the tool's own CLI or API |
| `coexist` | Nothing to install; harness stays out of its way |
| `channel` | A way to reach the human |

```sh
harness integrate              # wire every tool found on this machine (user scope)
harness integrate --list       # what is known, at which level, and whether it is here
harness integrate claude codex # only these
harness integrate --dry-run    # show what would change
harness integrate --remove     # take it all back out
```

**What `integrate` never does:** it does not replace a file it did not write. Hooks are merged into the
tool's own settings file next to whatever is there; the contract goes into a marked block; skills are links.
Before the first change a backup is kept, and `--remove` restores the file byte for byte when nothing else
changed in the meantime. Secrets in those settings files are never printed.

**Scopes.** `--scope user` (the default) wires the tool for this engineer on this machine and writes nothing
into any repository. `--scope project` writes the shared, committed wiring of one repository (an `AGENTS.md`
block and portable hooks that stay silent where harness is not installed). `--scope local` wires one checkout
only, in files that are not committed.

## The hook dialect

Every hook is the same program, `harness hook <event> --agent <tool>`, and speaks a deliberately small
dialect so that one implementation serves every tool that has hooks:

- **context** is plain text on stdout;
- **a refusal** is exit code 2 with the reason on stderr;
- nothing else, except Claude Code's native "ask" for an interactive permission prompt.

Hooks **fail open**: malformed input, an unknown event or a crash inside harness never breaks the agent — the
error goes to the journal and `harness doctor` shows it. In a repository that has not run `harness init`,
every hook is silent. `HARNESS_HOOKS=off` silences them everywhere.

| Event | What harness does |
|---|---|
| session start | Brief: who you are, the time, the task in hand, its clock, open items, relevant memory |
| human message | Logs the message, attaches the time and the task line, records an approval typed in the chat |
| before a tool call | Authorization gate: undoable work passes silently; an irreversible action is stopped and asked |
| after a tool call | Marks progress; confirms a native approval was actually used |
| stop | The stop gate: refuses while the Definition of Done has open items or a message is untriaged |
| before compaction | Says what must survive the summary (Claude Code) |
| session end | Keeps the transcript with the evidence |

## Claude Code — `enforced`

**Installs** (user scope): seven hooks merged into `~/.claude/settings.json`, the contract in a marked block
of `~/.claude/CLAUDE.md`, the skill at `~/.claude/skills/harness`.

**Or as a plugin**, which brings the same hooks and skill:

```text
/plugin install harness --marketplace Danceiny/harness
```

Choose one. With both installed every hook runs twice; `harness doctor` warns about it.

**Verified:**

- the hook contract, event by event, in the test suite (`tests/test_hooks.py`), including through the real
  launcher;
- a real Claude Code client (2.1) driven against a scripted stand-in model endpoint, once with the hooks in
  settings and once with this repository loaded as a plugin (`claude --plugin-dir`): the brief reached the
  model's context; `git push --force origin main` was refused before it ran and a request was filed; ending
  the turn with open items was refused and the session continued; repeated stops without progress ended in
  `stalled` with a notification instead of a loop; undoable commands ran without a prompt; as a plugin, the
  skill was offered to the model;
- `claude plugin validate .` passes. Installing from the marketplace line above was not exercised: it needs
  the repository to be reachable by the client.

When you are present in an interactive session, an irreversible action becomes Claude Code's own permission
prompt; allowing it there counts as the approval. In headless runs, or when you have been away, it is refused
and a request is filed instead — a prompt nobody will click would hang the run.

## Codex CLI — `documented`

**Installs** (user scope): six hooks in `~/.codex/hooks.json`, the contract in `~/.codex/AGENTS.md`, the
skill at `~/.codex/skills/harness`.

Two things to know:

- Codex reviews hooks before it runs them: open Codex, run `/hooks`, and trust the harness entries — again
  after each `harness integrate codex`, because trust is tied to the file's content.
- Codex has no native "ask" for a tool call. An irreversible action is refused and a request is filed; you
  answer with `approve <id>` in the chat or `harness auth approve <id>`.

**Verified:** the hook dialect with the Codex event shapes, in the test suite. **Not verified:** a live Codex
session end to end. Treat it as built to the published contract until you have seen it work on your machine;
`harness doctor` tells you whether the hooks file is in place and current.

## ZCode, Qoder, MiniMax Code, dsh, and anything that reads `AGENTS.md` — `contract`

**Installs:** the skill in the tool's skills directory where it has one (`~/.zcode/skills`, `~/.qoder/skills`,
`~/.minimax/skills`, and `~/.agents/skills` for tools that share it); with `--scope project`, the contract in
the repository's `AGENTS.md` (and a rule file for Qoder).

Nothing enforces the contract in these tools: the agent is *told* how to work, and a model that ignores
instructions can. To get enforcement back, let harness hold the loop from outside:

```toml
# engineer.toml — a runner is the tool's own headless command line; {prompt} and {model} are filled in
[runners.myagent]
command = ["myagent-cli", "--model", "{model}", "--prompt", "{prompt}"]

[tiers.flash]
agent = "myagent"
model = "the-model-you-use"
```

```sh
harness drive          # runs the agent on the task in hand until the Definition of Done passes
```

harness ships runners for `claude` and `codex` only. For any other tool, take the headless invocation from
that tool's own documentation — it differs per tool and version, and harness does not guess it.
ZCode can load Claude-format plugins, which may bring the hooks with it — that route is `experimental`:
nobody has verified it end to end.

## LoopX — `bridge`

[LoopX](https://github.com/loopx-project/loopx) keeps long-running goals alive across sessions and agents.
harness gives each of its todos a real finish line.

```sh
harness loopx bind <goal-id>     # this project's tasks belong to that goal
harness loopx push               # add the task in hand as a todo
harness loopx show
```

While a project is bound (and `[loopx] mirror` is on, the default), every new task is added to the goal as a
todo whose **completion validation command is the task's Definition of Done** — `harness dod check` for that
task. LoopX cannot complete the todo until harness says the task is done, and a closed task keeps answering
from its closing record however far the tree has moved on.

The bridge is one-way by design: claiming and completing a todo use LoopX's own lease protocol, so those stay
with LoopX. The binding belongs to the engineer, not the repository. A refusal or an error from LoopX never
costs the task.

**Verified** against LoopX 2.3.0 with a throwaway registry: bind, push, mirroring on task creation, priority
mapping, and the validation command.

## OpenViking — `bridge`

[OpenViking](https://github.com/volcengine/OpenViking) is a context database for agents. harness uses it as
the long-term memory behind its own files.

- `harness memory add` writes the file **and** commits the fact to OpenViking as a session.
- `harness memory search` adds what the server recalls to what the files hold.
- The session brief recalls what is relevant to the task in hand.
- A closed task leaves a case record: what was asked, what was done, what proved it.

```toml
# engineer.toml
[memory]
backend = "auto"            # "auto": use OpenViking when configured · "files": never · "openviking": require it

[memory.openviking]
url = "http://127.0.0.1:1933"
api_key_env = "OPENVIKING_API_KEY"   # the key is read from the environment, never stored or printed
```

With `backend = "auto"` and no `url`, harness uses the server the `ov` CLI is configured for. A server that is
down never stops the work: the files remain the source of truth.

**Built from** OpenViking's published HTTP API and tested against a stand-in server implementing those
endpoints. **Not verified** against a running OpenViking server.

## Orca and CC Switch — `coexist`

**Orca** runs agents in panes and installs hooks of its own. harness merges its hooks next to them, leaves
them untouched on removal, and records which pane a session ran in.

**CC Switch** decides which provider and model sit behind a model alias. harness routes by alias (`opus`,
`haiku`, …) and never writes CC Switch's files — so switching providers there changes what the tiers run on
without touching harness. `harness doctor` shows what the aliases currently point at, because "flash" quietly
pointing at the flagship (or the reverse) is worth knowing.

## Key — `channel`

Inside a Key workspace (a HappyClaw-family chat workspace), `harness integrate key` points the `[notify]`
channel at it: approval requests, stalls and new standing grants reach you in your chat. You answer where the
agent is listening — `approve <id>` typed in its conversation reaches harness through the agent tool's
message hook — or with `harness auth approve <id>` in a terminal.

**Verified** with a stand-in for the workspace's message tool; not exercised in a live workspace.

Outside one, `[notify] command` takes any program — see
[configuration](configuration.md#notify-reaching-the-human).

## Adding a tool

An integration is a small class in `src/harness/integrations.py`: how to detect the tool, which files it
reads, and which actions (hooks file, contract block, skill link) apply at which scope. If the tool has
hooks that can inject text and refuse an action, it can reach `documented` with no new hook code. State the
level honestly, and say in this page what you verified and how.
