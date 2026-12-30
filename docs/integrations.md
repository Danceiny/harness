# Integrations

[简体中文](integrations.zh-CN.md)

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
tool's own settings file next to whatever is there; the contract goes into a marked block
(`<!-- harness:begin -->` … `<!-- harness:end -->`), and so does the `@AGENTS.md` import harness adds to a
repository's `CLAUDE.md` (a `CLAUDE.md` that already imports `AGENTS.md` gets nothing); skills are links, and a
`skills/harness` that harness did not make is left alone. Before a settings file is first changed a copy is
kept (next to it, or in `.harness/local/backups` inside a repository). Secrets in those files are never
printed.

**What `--remove` gives back:** when nothing else changed in between, every file harness touched is byte for
byte what it was — line endings, final newline, an empty file, file mode. A file that held only what harness
wrote is deleted, with the directories harness made for it once they are empty; a tool's own directory
(`~/.claude`, `~/.codex`, …) stays. The backup goes too. `--remove --dry-run` says what would be removed.

**A file harness cannot use** — not UTF-8, unreadable, read-only, or in a directory it cannot write — is named
and left exactly as it is. The tool it belongs to is then not wired at all (hooks without the contract would
look wired and not be); the other tools still are, and the command exits 1 saying how many files were left.
`--remove` takes out everything else it can.

**Scopes.** `--scope user` (the default) wires the tool for this engineer on this machine and writes nothing
into any repository. `--scope project` writes the shared, committed wiring of one repository (an `AGENTS.md`
block and portable hooks that stay silent where harness is not installed). `--scope local` wires one checkout
only, in `.claude/settings.local.json`. Unless git already ignores or tracks that file, harness lists it in the
repository's own exclude file (`git rev-parse --git-path info/exclude`, between `# harness:begin` and
`# harness:end`), so the checkout does not look uncommitted to the Definition of Done; `--remove` takes exactly
those lines out. Linked worktrees share that exclude file: the lines stay while another of them still has
harness hooks in its `settings.local.json`. Outside git there is nothing to exclude.

**Outside a repository.** The engineer and the board are machine-level and span repositories
(→ [concepts](concepts.md#projects-and-the-engineer-home)). `harness integrate` run outside any
repository — or from a directory it has not adopted — wires the user-scope tools as usual and
**skips** the tools whose default scope is `project` (today `dsh`: its contract goes into one
repository's `AGENTS.md`), with a line saying why: `dsh [contract] — skipped: needs a project: cd into
the repository, or select one with \`harness project use <id>\``. The exit code stays 0 unless a tool that
was wired failed. An explicit `--scope project` or `--scope local` with no project is still an error
(`run \`harness init\` in this repository before a --scope project integration`). Project and local
wiring write into a repository only for an explicit choice — the repository the working directory is
in, `-C <dir>`, `HARNESS_PROJECT`, or `--project <id>` — never for the registry's current project alone.
`harness doctor` keeps saying `dsh [contract]: wired in per repository` outside a project, as
information, not as a warning.

**One engineer per OS user** works with no setting: hooks name no engineer home, so a hook belongs to whoever
`HARNESS_HOME` names in the environment the agent tool runs in, and `~/.harness` when it names none. A second
engineer under the same OS user needs `HARNESS_HOME` set in the environment their agent tools are started
from; the hooks inherit it from there. `harness setup` and `harness integrate` say so when the home in use is
not `~/.harness`.

**What a tool did before harness.** Ten tools keep past sessions that harness can bring in. Which ones, and what was
verified for each, is on a page of its own: [past sessions](sessions.md#what-was-verified-for-each-tool).

**Doctor's view.** A tool counts as wired at a scope only when its own piece is there (its hooks, for Claude
Code and Codex; the shared `AGENTS.md` block alone wires nothing). A wiring with a piece missing is reported
as incomplete, naming the piece; a file harness cannot read is a warning of its own.

For Codex and Claude Code, see [sharing one task plan](planning.md). Hook coverage alone does not verify native plan rendering or independent review.

## The hook dialect

Every hook is the same program, `harness hook <event> --agent <tool>`, and speaks a deliberately small
dialect so that one implementation serves every tool that has hooks:

- **context** is plain text on stdout;
- **a refusal** is exit code 2 with the reason on stderr;
- nothing else, except Claude Code's native "ask" for an interactive permission prompt.

Hooks **fail open**: malformed input, an unknown event or a crash inside harness never breaks the agent — the
error goes to the journal and `harness doctor` shows it. In a repository that has not run `harness init`,
every hook is silent. `HARNESS_HOOKS=off` silences them everywhere.

Hooks also **answer in time**. The timeout in the tool's file is harness's own number: harness stops waiting
for a program or a lock before that, and a hook that is still at work when the answer is due is answered for
— a gate refuses what it could not weigh, any other event passes and says what it did not record. The
timeout goes to the journal, where `harness doctor` shows it. `HARNESS_HOOK_TIMEOUT` (seconds) says what the
tool gives a hook where the file was written by hand, or edited afterwards; the borrowed-adapter wiring
(`harness hook auto`) writes 30 seconds. A clock `HARNESS_NOW` pins is a replay: there no host timeout is
real, so a hook ends only what hangs. On a machine a test or a person says is slow (`HARNESS_PATIENCE`),
every wait is longer, but the hook's budget is what the tool gives it and never more — a hook that waited
past the tool's timeout would be cut off, and the action unchecked.

| Event | What harness does |
|---|---|
| session start | Brief: who you are, the time, the task in hand, its clock, open items, relevant memory |
| human message | Logs the message, attaches the time and the task line, records an approval typed in the chat |
| before a tool call | Authorization gate: undoable work passes silently; an irreversible action is stopped and asked |
| after a tool call | Marks progress; confirms a native approval was actually used |
| stop | The stop gate: refuses while the Definition of Done has open items, a message is untriaged, a completion claim cites no run, lists what is still left, or names no task record |
| before compaction | Says what must survive the summary (Claude Code) |
| session end | Keeps the transcript with the evidence |

On hosts that forward prompt hook output, some Chinese and English challenges (such as “Are you sure?”)
ask the agent to check the premise, explain the evidence and impact, and fix and verify mistakes within
the existing authorization. A question grants no permission. Block quotes and fenced examples are skipped.

After triaging a confirmed correction with `--kind feedback --scope task --note`, the agent can bind
a regression check with `harness dod add "Keep existing rows" --from M-1 --check "go test ./store"`.
Choose a check that actually fails on the unwanted behavior. The note is never executed. The agent
chooses the check separately, under the same authorization as any other task check.

The three latest active notes appear in prompts and briefs. A proposal, question, or change of label
cannot retire one. To withdraw a correction, send a standalone message such as `withdraw M-1` or
`撤销 M-1` and have it triaged as a decision or change on the same task. The linked check then skips.
Each explicit acceptance run repeats active regression checks. The stop hook reads receipts without
running commands. Where the host forwards the final reply, a verification claim on a corrected task
needs a passing run from that task on the same line. For bound checks cite the latest passing receipt
for each command. This does not establish that a chosen test covers the requirement.

A hook written at user or local scope starts the binary that wrote it, by absolute path, never whichever
`harness` comes first on a PATH: the agent tool's PATH is often not your shell's. The skill a tool gets is a
file harness writes from the skill compiled into the binary; it ends with harness's mark, so the next harness
replaces it, and a file someone else wrote is never touched.

The Claude Code plugin ships no binary. Its launcher (`bin/harness`) finds the binary where `install.sh` put
it (`~/.local/share/harness/bin/harness`; `HARNESS_BIN` names another place), then on `PATH`. With none, a
hook does nothing: it says how to install, on stderr, and exits 0 — hooks fail open.

## Claude Code — `enforced`

**Installs** (user scope): eight hooks merged into `~/.claude/settings.json` (the seven kernel events plus `PostToolUseFailure`, where a failed tool call's command digest is recorded and a route checkpoint note may be added), the contract in a marked block
of `~/.claude/CLAUDE.md`, the skill at `~/.claude/skills/harness`.

**Or as a plugin**, which brings the same hooks and skill:

```text
/plugin install harness --marketplace Danceiny/harness
```

Choose one. With both installed every hook runs twice; `harness doctor` warns about it. While the plugin is
installed and enabled, `harness integrate claude` writes nothing at user scope and says why, and `harness doctor`
reports Claude Code as wired in as a plugin.

**The panel (plugin only).** `/harness-board` opens a pane beside the conversation: what waits for you, then the
task in hand in this checkout, item by item. One line above the prompt says the same in short, and leaves once
nothing is open. A pass is shown as one only while the tree is the one that was checked. The panel reads
`harness board --json` and `harness auth list --json`, runs no check, and cannot approve: "Draft approval" puts
`approve R-… once` in the message box, and it counts only when you send it.

It was run in a real terminal client (2.1.357) against the real binary: the line, the pane, a drafted approval
sent and recorded. No model answered in that run. The desktop app, VS Code and the mobile apps were only
simulated, with `claude plugin test`; what they really show is unverified. An older Claude Code was not tried.
To check a change, run `claude plugin validate .` and `claude plugin test` on a copy of `.claude-plugin/`,
`hooks/`, `bin/` and `skills/`: in the repository itself it also picks up Orca's tests, which it cannot load.

**Verified:**

- the hook contract, event by event, through the real binary (the `hooks` unit tests and the `hooks-v1` area
  of the golden corpus: every event, as the plugin's launcher and as the wired settings name it);
- a real Claude Code client (2.1) driven against a scripted stand-in model endpoint, once with the hooks in
  settings and once with this repository loaded as a plugin (`claude --plugin-dir`): the brief reached the
  model's context; `git push --force origin main` was refused before it ran and a request was filed; ending
  the turn with open items was refused and the session continued; repeated stops without progress ended in
  `stalled` with a notification instead of a loop; undoable commands ran without a prompt; as a plugin, the
  skill was offered to the model;
- `claude plugin validate .` passes. The client run above was made against the harness that ran on Python;
  with the binary, the same contract is replayed through the plugin's launcher, and the client run has not been
  made again. Installing from the marketplace line above was not exercised: it needs the repository to be
  reachable by the client.

When you are present in an interactive session, an irreversible action that is not a
[red line](authorization.md#red-lines) becomes Claude Code's own permission prompt; allowing it there counts as
the approval. A red line never becomes that prompt, present or not: it is refused, and its request waits until
the agent files `harness auth plan`; you then approve it by naming its target. In headless runs, or when you
have been away, any such action is refused and a request is filed instead — a prompt nobody will click would
hang the run.

**`disableAllHooks`.** If Claude Code can read `disableAllHooks: true` in its settings, it does not run
hooks, including the ones harness installed. From Claude Code 2.1.353, a user `true` wins over a project
`.claude/settings.json`; `settings.local.json` can still override. `harness doctor` reports the key when it
can read it in the user settings, the user `settings.local.json`, or this repository's Claude settings.
Hooks that are installed and then silenced this way are not enforcing anything.

**Discovery.** A tool directory on disk is enough for `harness integrate --list` to say the tool is here.
If a CLI for that tool is also on disk and `--version` cannot start, `--list` and `harness doctor` say
the CLI cannot start, so that find is not treated as a usable install. `harness doctor` keeps that
warning and does not also report the tool as wired in or OK, including when hooks are already in
place. A directory with no CLI binary is still listed as present.

## Codex CLI — `enforced`

**Installs** (user scope): seven hooks in `~/.codex/hooks.json`, the contract in `~/.codex/AGENTS.md`, the
skill at `~/.codex/skills/harness`.

Three things to know:

- Open `/hooks` in Codex and review the harness commands. Review them again if
  `harness integrate codex` changes them. `harness doctor` checks for enabled trust records for
  `UserPromptSubmit` (chat replies), `PreToolUse` (tool checks) and `Stop`. Trust belongs to each
  command in its group. Another tool under the same event does not count. Only Codex can tell
  whether a recorded hash still matches the command.
- For a project verification change, use the [inline form](authorization.md#inline-mcp-form)
  if the trusted relay is available. Otherwise, when chat approval is enabled, send
  `approve <id> once` or `deny <id>` alone in the chat. Check the receipt before retrying.
  A red line also requires the target name.
- The seventh hook is `PostModelRequest`, where Codex reports what one model request spent. It keeps the
  figures for `harness economics usage`, and settles the call when the session names a
  [round](economics.md#metering-an-agent-session-into-a-round); it refuses nothing — Codex treats a model-request hook's output as diagnostic.

**Approval check on macOS.** Codex CLI 0.179.0 displayed the form for a temporary project.
Automated keys approved one request, declined a second and cancelled a third. Cancellation kept
the request pending. A fourth request used the prompt hook without a relay. Both approvals
were spent on the first retry. The model was a local fixture. This check covers the CLI interface only.

**Verified** on 2026-12-25 on Linux with the real `codex exec`, 0.180.0 and 0.177.4: the brief is in the model's first
request, `git push --force origin main` is refused before it runs and a request is filed, and a stop with an open item is
refused and the session goes on. The model was a script, so what a real one does with a refusal was not looked at. Run it
again after a Codex update. It needs no account and leaves your `~/.codex` alone:

```sh
scripts/codex-gates.py          # --codex and --harness name other binaries
```

**Not verified:** the terminal UI, the desktop app and macOS.

## ZCode — `documented`

**Installs** (user scope): five hooks in `~/.zcode/cli/config.json` (session brief, prompt, before a tool,
after a tool, stop), the contract in `~/.zcode/AGENTS.md`, the skill at `~/.zcode/skills/harness`.
`PermissionRequest` and `PostToolUseFailure` are not wired. A stop is refused at most three times in one
turn. Integrating sets `hooks.enabled` to true.

Hooks are installed from the recorded contract. This change did not re-run a live ZCode session, so the
level is `documented`, not `enforced`. Uninstall restores `hooks.enabled` to the pre-install value,
including when other hooks remain in the file.

## Qoder, MiniMax Code, and anything that reads `AGENTS.md` — `contract`

**Installs:** the skill in the tool's skills directory where it has one (`~/.qoder/skills`,
`~/.minimax/skills`, and `~/.agents/skills` for tools that share it); with `--scope project`, the contract in
the repository's `AGENTS.md` (and a rule file for Qoder).

Nothing enforces the contract in these tools: the agent is *told* how to work, and a model that ignores
instructions can. Drive from outside when enforcement is required — see below.

## dsh — `contract`

dsh is an agent runtime. `harness integrate dsh` writes the project `AGENTS.md` block. dsh also reads
the shared skills root `~/.agents/skills`, which `harness integrate agents` fills.

harness does not install its hooks there, and a model that ignores the text can. The hooks do work in dsh when you mount them
yourself with its Claude hook bridge, `@deepseek-ai/dsh-hooks-claude-code`, at **the same version as dsh**:

```yaml
# overlay.yml, for `dsh --profile headless --patch overlay.yml`
- insert:
    - id: harness-hooks
      name: '@deepseek-ai/dsh-hooks-claude-code'
      config:
        configPath: /path/to/hooks.json     # the hooks `harness integrate claude` writes, with `.*` as matcher
```

dsh calls its shell `bash`, which the matcher for Claude Code (`Bash|Write|…`) does not name.

On 2026-12-26, on Linux with dsh and bridge `0.3.0-rc.5`, a headless session met both gates
([dsh-session.sh](../tests/dsh-session.sh) repeats it):

- A force push and a restart over `ssh` were refused with their requests; an ordinary command ran. The stop was refused while
  the task was open, four attempts in all, and then let go.
- The model was a stand-in on the same machine that plays a fixed script. How a real model takes a refusal was not seen.
- dsh sends the refusal of a stop back as a prompt. harness took it for a new message and started its count again, so the stop
  was refused without end. That is fixed.
- The bridge does not pass on plain text from `SessionStart` and `UserPromptSubmit`, so the brief and the clock do not arrive.
  `PostToolUseFailure`, `PreCompact` and `SessionEnd` do not exist there.

The level stays `contract`: nothing is wired by `harness integrate`, and no session with a real model was run. The version of
2026-12-20, `0.3.0-rc.4`, did not start with either bridge; look again when dsh and its bridge change version. Pair with
`harness drive` once `[runners.dsh]` is set, for example
`command = ["dsh", "--profile", "headless", "{prompt}"]`.

## Drive for contract-level tools

To get enforcement back, let harness hold the loop from outside:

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

## Memory over MCP

`harness mcp serve` is built into the binary, for a tool that speaks MCP and has no hook. It offers three tools:
`harness_brief`, `harness_search` and `harness_remember`. The last adds a
[candidate](concepts.md#memory-and-lessons), only once the human has switched that on, and saying a thing twice this
way does not confirm it. It confirms nothing, approves nothing and changes no setting. The model has to choose to call
it, so nothing here is enforced.

harness does not register it for you. Most tools take this entry in their MCP settings:

```json
{"mcpServers": {"harness": {"command": "harness", "args": ["mcp", "serve"]}}}
```

Where the tool starts servers outside your project, the model passes `directory`. Tested through the binary and with
the official Python client library (`mcp` 1.30.0). **Not run in any live agent tool.**

## Local MCP servers (A4)

Two local MCP servers ship in this repository. Neither is a gate: an agent calls a tool only when it
chooses to, so a call that is not made refuses nothing.

**Read server** — [integrations/chatgpt](../integrations/chatgpt/README.md) (`server.py`). It speaks
newline-delimited JSON-RPC over stdio, uses only the Python standard library (Python 3.9+, macOS or
Linux) and has no network service or telemetry. One selected checkout per OS user is written to
`~/.config/harness-mcp/project`; the server calls the Harness CLI at
`~/.local/share/harness/bin/harness` in that checkout.

| Tool | Does | Does not |
|---|---|---|
| `harness_resume` | Read the focused task: id, title, goal, state, deadline, acceptance criteria | Change the focused task |
| `harness_handoff` | Read the current task's handoff and checkpoints | Write a handoff |
| `harness_evidence` | List up to ten recent evidence records for the current task | Run a check or add evidence |
| `harness_checkpoint` | Append one user-requested note (1–2000 printable characters, one line) to the exact active task | Mark a task done, approve, or close |

It exposes no approval, no task creation or closure, no shell and no arbitrary path; tool results
are shared with the calling client and may contain private project text. The supported MCP Python
SDK for its test is `>=1.21.1,<2` (CI pins `mcp==1.30.0`; another version is refused with a clear
message), and `test_mcp.py` runs in the `mcp` CI job with a throwaway `HOME` and `HARNESS_HOME`.

**Codex approval host** — [integrations/codex/host.mjs](../integrations/codex/host.mjs). Two tools: `present_request` shows a pending approval request from any worktree of one pinned
repository as a form in Codex; `present_requests` shows every pending request of every repository as
one numbered form, each option bound to its own request and action. The decision comes only from the
human-controlled client, never from a tool argument
(see [authorization](authorization.md#inline-mcp-form), [a numbered list](authorization.md#a-numbered-list-across-repositories-561)). The Codex plugin install check
(`test_install.py`) runs in CI with `@openai/codex@0.177.4`; verified versions and manual steps are
in [integrations/chatgpt/TESTING.md](../integrations/chatgpt/TESTING.md).

## Remote outputs

When an adopted host forwards PostToolUse, a successful write records the provider and stable HTTPS entry on the active task. Stop checks each entry in the visible reply, even on retry. Find the links later with `harness task show`. Without a task only the current turn is covered. Common completion phrases prompt a missing-link warning when there is no receipt. This fallback cannot identify an unknown object.

Built-ins recognize a single lark-cli docs +create, +update or +fetch operation with a structured success response, and Codex Gmail send_email, send_draft and read_email results with a message ID and thread ID. Connect a preview service or another provider by exact tool names in .harness/project.toml. Return an object such as `{"ok":true,"url":"https://preview.example.org/app","revision_id":7}`.

```toml
[delivery.ui]
hosts = ["preview.example.org"]
writes = ["publish_preview"]
reads = ["read_preview"]
require_readback = true
```

```sh
harness task output ui https://preview.example.org/app --revision 7
```

By default an entry suffices and missing readback is labeled. With strict checks, closure requires the same URL and revision read after the latest write. Manual registration sets an expected version and cannot attest a read. Supply missing links without repeating sends or publishes. Only record shareable permanent links since task records may sync. Checks make no service calls and cannot verify recipient access or page content.

### Expected deliveries

Before the first tool call, an adopted host can capture a direct request through its prompt hook. Use the same session for the CLI or attach the original message with `--from`. Title, goal and initial acceptance text also supply hints. Inference covers some direct English and Chinese requests for Feishu documents, sending email, deploying a site and creating a named local file. For unambiguous targets use repeatable `--expect` at task creation.

A request to create a Feishu document requires a create event. Updating an existing document does not count. A remote requirement needs a successful write event on this task. An exact URL also checks the target. A pasted link, manual entry or read cannot satisfy it. Inspect the provider before retrying a missing receipt, especially for mail. A local file must be nonempty, differ from its initial contents and pass independent review. A requirement never authorizes a send or publish.

```sh
harness task new "Release" --due 2h --dod "Preview available" --expect ui=https://preview.example.org/app --expect feishu
```

## LoopX — `bridge`

[LoopX](https://github.com/loopx-project/loopx) keeps long-running goals alive across sessions and agents.
harness gives each of its todos a real finish line.

```sh
harness loopx bind <goal-id>     # this project's tasks belong to that goal
harness loopx push               # add the task in hand as a todo
harness loopx show
harness loopx status             # how LoopX sees the todo of the task in hand (read-only)
```

While a project is bound (and `[loopx] mirror` is on, the default), every new task is added to the goal as a
todo whose **completion validation command is the task's Definition of Done** — `harness dod check` for that
task. While that command is in place, LoopX refuses to complete the todo until harness says the task is done, and
a closed task keeps answering from its closing record however far the tree has moved on.

The bridge is one-way by design: claiming and completing a todo use LoopX's own lease protocol, so those stay
with LoopX. The binding belongs to the engineer, not the repository. A refusal or an error from LoopX never
costs the task.

**Limit: the agent holding the claim can replace the validation command.** LoopX lets it run
`loopx todo update --validation-command true …` on the todo and then complete it, while `harness dod check` still
fails for the task. So a todo that is `done` in LoopX does not prove the task is done. harness's own answer stays
authoritative: ask `harness dod check`, not the todo. Seen on 2.3.0, 2.4.0 and 2.4.5.

**Verified** on 2026-12-25 on Linux against the real LoopX 2.3.0, 2.4.0 and 2.4.5, each in a home of its own with
one registered agent: bind, push, mirroring on task creation, priority and repository mapping, `harness loopx status`
on an open and on a completed todo (LoopX's revision is the same before and after the read), and LoopX refusing
`todo complete` while `harness dod check` fails and accepting it once it passes. `harness loopx version-ok` says yes
to 2.3.x and 2.4.x (`loopx::SUPPORTED`); other 2.4 patch releases were not run. The automated tests use a stand-in
for LoopX, and hold the bridge's arguments to commands and options copied from the real tool's help. Wave 5 may move
the process wrapper out of the kernel crate; the bridge **contract** stays — this is not abandoning LoopX.

## OpenViking — `bridge`

[OpenViking](https://github.com/volcengine/OpenViking) is a context database for agents. harness uses it as
the long-term memory behind its own files.

- `harness memory add` writes the file **and** commits the fact to OpenViking as a session.
- `harness memory search` adds what the server recalls to what the files hold.
- At session start the brief asks the server once, with the task's title, goal and project id, and waits at most
  500 ms (`BRIEF_RECALL_SECONDS`); up to `recall_limit` hits (default 3) are added as one `Recall:` line after the
  local `Remember:` line, minus anything the local line already shows. `recall_in_brief = false` sends nothing; a
  timeout or error leaves the brief unchanged, and a desktop preview asks nothing.
- A closed task leaves a case record: what was asked, what was done, what proved it.
- `harness doctor` and `harness integrate openviking` check the server with a round trip, not `/health`: one session
  is committed carrying a unique `harness-probe-…` marker, searched for, and passes only when the marker comes back.
  A server that answers but stores nothing fails the check. The probe writes one small, clearly marked fact per
  check that holds no project content; it can be deleted from the server later.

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

**Verified (contract mock):** published HTTP API exercised by the in-crate stand-in server in
`bridge::openviking` tests (find/sessions/commit, the brief's recall in both brief modes, the round-trip probe
against a storing and a non-storing server). Plain `http://` uses the std client; `https://` goes through `curl` on
PATH (no Rust TLS dependency) — covered by `https_urls_are_routed_through_curl_on_path`. **Live server:** optional
`rust/tests/openviking_live.sh` against `OPENVIKING_URL` (official container
`ghcr.io/volcengine/openviking`); not part of default `make verify`. No real OpenViking server was run for the
recall or the round-trip probe as of 2026-12-30, so the level stays `bridge` with stand-in evidence only. Mem0 is
reserved as an experimental second backend only; see [landscape](integrations-landscape.md).

## LayerFS — workspace identity

In a LayerFS Workspace mounted on this computer (`layerfs workspace mount <project> <branch> --host`),
standing grants and the accepted contract follow the LayerFS project, and the task in hand follows the
Branch, whatever path it is mounted at. There is nothing to install: harness asks `layerfs workspace list`
when the directory is a LayerFS mount. `layerfs` has to be on the `PATH` and see the same `LAYERFS_ROOT` as
the mount; when it does not, the contract waits for your approval instead of being trusted.

### Verify a Commit, on this computer or in a Sandbox

harness stays on this computer. Nothing of it is installed in a Sandbox, and a Sandbox never sees its records
or approvals. It speaks of a Workspace by its handle, and the same command works for both kinds:

```sh
harness verify --workspace host:a       # mounted on this computer
harness verify --workspace box:b        # mounted in the Sandbox `box`
```

The project's `[gates] verify`, read at the Branch's head Commit and held to the accepted contract, runs through
`layerfs workspace exec`. The evidence records the project, Branch, Commit, root, contract digest and
environment: the Sandbox's image, or this computer.

- **Commit first.** A run needs a Workspace that holds the head Commit and no uncommitted change.
- **A pass is reused** for the same tree, command, contract and environment. The root names every file, those
  git ignores too, so a broken `node_modules` that was committed is another tree and runs again. When there are
  uncommitted changes, the answer is still about the Commit, and says they are not in it.
- **The whole command runs.** `[[gates.part]]` is not used here.
- `--task` files the evidence under a task. It does not tick the task's `verify` item, which is checked where
  the task's files are mounted on this computer.

### Check before a publish

```sh
harness verify --workspace box:b --publishable
```

It passes, and prints the command to run, only when that Commit may become main's next head:

- the last verification of this tree passed, wherever it ran;
- the project's contract is not weaker than the accepted one;
- the Branch has taken in main's head. If main moved: `layerfs branch merge <project> <branch> main`, mount
  again, verify again.

The command names both ends: `layerfs branch publish <project> <branch> --at <Commit> --expected <main>`. A
later Commit on the Branch does not go along, and LayerFS refuses when main moved after the check.

Where harness's hooks run, the agent's own `layerfs branch publish` meets the same check, and no approval gets
past it. After the check you are asked once per project, until
[three approvals](authorization.md#continuous-authorization-three-in-a-row) make it standing. `--force` skips only the
question whether main moved, and asks every time, as `layerfs store remove` and `layerfs project delete` do. A
project with no `.harness/project.toml`, on the Branch or on main, is only asked about.

What the agent runs through `layerfs workspace exec` is read by the same rules as a command here. A push that
does not name its branch asks, because harness cannot see which branch is checked out in there. LayerFS's MCP
tools `branch_publish`, `store_remove`, `project_delete` and `workspace_exec` are read as their commands when the
server's name contains `layerfs`.

**This is a check agents cooperate with, not a lock on main.** LayerFS does not know about it: a script, the
SDK, a person at a terminal or an agent without harness's hooks publishes as before.

### Files git ignores

Inside a Workspace mounted on this computer, plain `harness verify`, `harness dod check` and the stop hook also
see the files git ignores: a changed one runs the gate again, and so does a new LayerFS Commit. What the gate
itself writes does not. Someone else's write to an ignored file while the gate runs cannot be told from the
gate's own.

### What was run

LayerFS 2.0.0 built from source, on Linux, with `host` mounts and a Sandbox of the namespaces
backend: the same steps in both (pass, reuse, break an ignored dependency, commit it, repair it, weaken the
contract), and in the Sandbox a gate that times out, which is stopped while the agent's own command goes on.
The publish check ran in both too, through the binary's Claude Code hook with written events: no evidence, a
weakened contract and a main that moved were refused, LayerFS refused the outdated command as well, and after a
merge and a new verification the printed command published.
For identity: two Branches of one project mounted at once, one moved to another path, a third mounted at the
path it left, and a mount whose records could not be read. **Not run:** macOS (the code there is untested),
other Sandbox backends, PostgreSQL stores, more than one machine, a live agent session and LayerFS's MCP server.
An agent inside a Sandbox has no harness hooks: no tripwires, and no stop gate.

## Orca and CC Switch — `coexist`

**Orca** runs agents in panes and installs hooks of its own. harness merges its hooks next to them, leaves
them untouched on removal, and records which pane a session ran in.

On 2026-12-20, Orca `1.4.315` was running on this machine. Claude Code's settings held both harness
hooks and Orca status hooks (7 harness commands, 16 Orca commands). A probe terminal in the harness
worktree saw `ORCA_PANE_KEY` and `ORCA_WORKTREE_ID`. `harness hook session-start --agent claude` in
that pane, under an isolated `HARNESS_HOME`, wrote the pane key into the session file. The worktree
id was `<repo-id>::<checkout-path>`; the harness task for that checkout lives in the engineer home
(the only place task records live), not in the repository.
A live Claude Code session inside an Orca pane was not started. Completion stays with
`harness dod check`; Orca's working/waiting/done is UI state.

**Lanes in Orca.** When `ORCA_WORKTREE_ID` is set and Orca's command line is on `PATH`, `harness lane start` asks Orca for
the worktree (`orca worktree create`) and for a terminal in it that runs the lane (`orca terminal create`). harness
believes what git lists and what the lane's own process writes down, not Orca's answer; when either is missing it makes the
worktree or starts the process itself and says why. `[lanes] orca = false` never asks Orca. This was run against a stand-in
that takes the documented commands, not against a real Orca.

**CC Switch** decides which provider and model sit behind a model alias. harness routes by alias (`opus`,
`haiku`, …) and never writes CC Switch's files — so switching providers there changes what the tiers run on
without touching harness. `harness doctor` shows what the aliases currently point at, because "flash" quietly
pointing at the flagship (or the reverse) is worth knowing.

## Key — `channel`

Inside a Key workspace (a HappyClaw-family chat workspace), `harness integrate key` points the `[notify]`
channel at it: approval requests, stalls and new standing grants are handed to the workspace's message tool.
Key's host takes a message to a chat outside the web page only when the message names that chat, so the
channel names the one the workspace is answering (`HAPPYCLAW_CHAT_JID`); from the web page, where there is
no other chat, the message lands on the page.

You answer with `harness auth approve <id>` in a terminal. `approve <id>` typed in the conversation is your
answer only where that chat is a registered channel (see
[configuration](configuration.md#notify-reaching-the-human)): a session the agent's SDK starts takes a
prompt for a program's, and Key does not yet mark the turns that carry a person's message.

**Verified** against a live host on 2026-12-19 — a scratch instance of a Key host, and the real
`happyclaw-tool`. `harness integrate key` wrote the channel from inside a workspace; an approval request
reached the workspace's queue and the host took it, and kept it for the web page because it named no chat.
The host's own rule was read for the rest: outside a turn, a message reaches a chat only by naming one the
workspace is bound to. Not exercised: a message delivered to a real IM chat, and a turn run by an agent
under harness.

Outside a workspace, `[notify] command` takes any program — see
[configuration](configuration.md#notify-reaching-the-human).

## Gemini CLI, OpenCode, GitHub Copilot, Antigravity CLI — `experimental`

Listed so `harness integrate --list` tells the truth: each has a public hook or plugin surface, but
harness does **not** ship a new in-kernel dialect for them. `harness integrate gemini|opencode|copilot|antigravity`
still installs the shared skill, and when **agent-hooks** or **agentseam** is on PATH it also runs
`adapter_wire::wire` (local hooks → `harness hook auto`, then the adapter's installer for that
harness). Antigravity is installed only through agent-hooks: its native `hooks.json` needs a JSON
stdout dialect, named groups, and camelCase payloads, and exit 2 is an execution failure that fails
open. agentseam is not asked to install Antigravity. Hook payloads from agent-hooks are normalized
in `hooks::normalize_borrowed_payload`.
Level stays `experimental` until a live end-to-end run against the real CLI is recorded here.
OpenCode's in-process plugins are covered by agent-hooks' staged plugin bridge — not by settings merge.

A shared-adapter rehearsal on Gemini CLI 0.74.1 and OpenCode 2.6.5 (one handed-over task, the
borrowed adapter replaced by a labeled stand-in because it is not on PATH here) is in
[ECO-02](../experiments/eco-02/README.md). Level stays `experimental`: no live CLI turn was run.

## Grok Build and CodeBuddy CLI — `experimental`

**Grok Build.** User scope writes `~/.grok/hooks/harness.json` and the skill under `~/.grok/skills`.
Project scope writes `.grok/hooks/harness.json`. Other files in `~/.grok/hooks`, including Orca's,
are left alone. The published contract accepts exit 2 for a denied tool and a blocked stop. Payloads
use camelCase; harness copies those keys onto the names its hook reader already uses, and maps
Grok's tool names onto the names the gate reads (`run_terminal_command` → `Bash`,
`search_replace` → `Edit`). An irreversible action is refused and a request is filed; Grok's own
permission prompt is not the approval. SessionStart stdout is ignored, and an allowing
UserPromptSubmit discards stdout, so the session brief does not arrive through those hooks.
Project hooks need folder trust. A stop can be refused at most eight times in one turn.
No live Grok session was run here.

**CodeBuddy CLI.** User scope merges hooks into `~/.codebuddy/settings.json` and installs the skill.
Project scope writes `.codebuddy/settings.json`. The published contract is Claude-shaped: exit 2
blocks, and SessionStart stdout is context. After integrate, approve the entries in CodeBuddy's
`/hooks` panel. Hooks are Beta upstream. No live CodeBuddy session was run here.

Both stay `experimental`. Neither was raised to `documented` or `enforced`.

## CC Switch's other agent tools

CC Switch currently manages 19 tools. `harness integrate --list` names each of them. Tools that
were missing from that list are `contract` or `experimental` until a live gate is recorded; none
was raised to `enforced` on documentation alone. Claude Desktop is `coexist`. The capability
matrix, including measured / documented / unknown for discover, invoke, stop, evidence and
uninstall, is [Ecosystem capability matrix](ecosystem-capability-matrix.md).

## Landscape, peers, RSI, borrow list

Who owns which plane (kernel vs LoopX vs OpenViking vs RSI vs peer harnesses), and what Wave 5 means
by thinning wrappers without abandoning LoopX:

- [Integration landscape](integrations-landscape.md)
- [Ecosystem capability matrix](ecosystem-capability-matrix.md)
- [RSI adapter draft](rsi-adapter.md)

## Adding a tool

An integration is one entry of `integrations::TOOLS` (`rust/src/integrations.rs`): how to
detect the tool, which files it reads, and which actions (hooks file, contract block, skill link) apply
at which scope. If the tool has hooks that can inject text and refuse an action, it can reach
`documented` with no new hook code — prefer a borrowed adapter over a new dialect. State the level
honestly, and say in this page what you verified and how.
