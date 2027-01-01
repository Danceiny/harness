# Past sessions

[简体中文](sessions.zh-CN.md)

The agent tools on your machine hold what you worked on before harness, and some of them throw it away after a
while. One command brings those sessions under harness, so you can find one, read it and go on with it:

```sh
harness session import --dry-run     # what is there; writes nothing
harness session import               # bring it in; safe to repeat
harness session list                 # this repository's, latest first (--all: every project)
harness session show 3f2a91c0        # where it worked, its transcript, how to go on with it
```

The installer counts them, for ten seconds at most, and names the command. Nothing comes in until you run it, and an
import sends nothing anywhere.

## What an import does

- **It reads the start and the end of each session**, not the whole: the title, the directory, the time and the
  model. What looks like a key or a password is taken out of the title. A file it cannot read is counted with the
  reason, and the rest comes in.
- **It links each transcript, it does not copy it.** The tool's file and harness's are one file on disk, so it
  takes no more space while the tool has it. After the tool deletes its own, harness's is the one that is left,
  and then it does. When the tool puts another file in its place, as Codex does when you go on with a session it
  had packed, the next import links that one too. Between two disks no link can be made: the session is listed
  without a transcript.
- **It keeps them as long as evidence**: 100 days from the import, or `[retention] evidence_days` when that is
  more. Then `harness gc --all` drops harness's link and the record together; without `--all` it looks only at the
  repository you are in. The tool's own file is never touched.
- **It leaves what is recorded as it is.** A second run adds what is new and fills in what was missing. Once the
  hooks are wired, harness records the sessions of your adopted repositories by itself.
- **One project does not hold up the others.** When harness cannot write down the sessions of one, the rest comes in,
  and the command names that project, says why, and ends with an error.

A session your tool holds in a database is listed without a transcript: ZCode, Grok Build and Hermes.

## Which project it belongs to

The first of these that holds:

1. Its directory is still there: the repository it is in, by the same rule as the hooks.
2. The tool wrote down where the repository came from: the repository here with that origin, or else the name
   that address gives.
3. Its directory is gone: the repository around the nearest directory that is left.
4. It lay beside two or more worktrees that all belong to one repository, and no other repository lies there:
   that repository. Your home and the temporary directories do not count.

Otherwise harness does not guess. The session keeps its directory and is listed with `-` as its project, in
`harness session list --all`.

## The ones people opened

The list shows the sessions a person opened. Programs open more: subagents, `codex exec`, automations, work that
`harness delegate` hands out. They come in too, and `--automated` shows them. Where a tool keeps the transcripts
of the subagents beside the session that started them, they stay with it and are only counted.

A session that another one started in Claude's desktop app, or that Orca gave its work, is in the list too: you may
have gone on with it yourself. What it was given to do is its title and its first request, and not
[something you said](#what-they-are-worth-remembering).

Codex and Grok Build can take over the sessions of other tools. A session one of them took over is left out while
harness can read the original, in the tool's files or its own. One you went on with in Codex is listed beside its
original.

## Going on with one

`harness session show` prints the command for Claude Code (`claude --resume`) and Codex (`codex resume`): their
command lines were checked for it. A session of another tool is opened in that tool.

## Making a task of one

When a session left work unfinished, make it a task:

```sh
harness task new "Round once" --from-session 3f2a91c0 --dod "one rounding, at the end"
```

`harness session show` prints this command ready to run. The handoff names the session, so whoever picks the task up
can read where it came from. Without `--goal` the goal is the session's first request, on one line and
[without what looks like a secret](#what-they-are-worth-remembering). That is a net, not a proof: read the goal
before you commit the record. A session of another repository is refused, with the command that works from here.

## What they are worth remembering

A model can read what past sessions came to and propose what to remember. You decide what is kept:

```sh
harness session distill --dry-run    # which sessions, how much, which model; sends nothing
harness session distill              # asks you, then has them read
harness session keep                 # what was proposed, with the words each one rests on
harness session keep K-1 K-3         # remember these (--drop: turn them down)
```

Without ids it reads this repository's sessions of the last 30 days (`--since`, or `--all` for every project):
the ones a person opened, that are at rest, and that went on since they were last read.

**What is sent, and where:**

- **A digest, not the transcript**: what you said, and how the agent ended each turn. No tool output and no files. A
  long session is cut to 16 KB. `harness session show <id> --digest` prints exactly what would go out.
- **Not what others wrote in your name**: what your tool marks as pasted, as selected in the editor or as added by
  itself stays out. A paste it does not mark goes out like what you typed.
- **Not what another session or a program asked for**: the instructions that another session or Orca started it with,
  what Orca's agents write to one another, a scheduled prompt in Claude's desktop app, what Cursor or Orca says by
  itself. What you add at the end of such a text stays out with it. A session in which nobody else spoke is not read at
  all. Where a tool does not say who wrote a message, it counts as yours: so does what Orca passes on without its usual
  opening, and whatever a script sends to Qoder.
- **What you type in Orca, without what Orca puts above it**: its notes, their lists and what they quote stay out. When
  in doubt, so does all that stands below them: where harness does not know the note, as above what you send through
  Slack or where a later Orca adds one, and where it cannot tell where your words begin, as below new rules for the
  agent, a change to its memory or the results of an automation. What you write in a group of Orca's agents stays out
  for the same reason.
- **Not what somebody else types where several people use one agent in Orca**: Orca says who writes when that changes,
  and not above every message. So from the first message of somebody else on nothing counts as yours, until Orca says
  that you write again; in a teammate's own chat that holds for one message. Orca does not always say it, and then what
  you type later in that session stays out too, as it does after a message that you open with such a note yourself.
  harness cannot tell a note that somebody typed from Orca's: once a teammate opens a message with the one that says you
  write again, what they type counts as yours until Orca next says who writes.
- **Without what looks like a secret**: keys, passwords, cookies, the addresses of chat bots, e-mail addresses,
  payment cards, and the mobile and identity numbers of mainland China are taken out first. Names, postal addresses
  and the numbers of other countries are not. It is a net, not a proof: a password in the middle of a sentence can
  pass, and so can one that only the heading above it gives away (`passwords:`, and under it `admin: …`).
- **To the model of the `scribe` role**, by way of Claude Code or Codex, at the provider your own settings give. The
  client is started without tools, hooks or MCP servers and leaves no session behind. Another runner is refused.
  Codex still names one tool to the model, for asking you a question, and adds your own `~/.codex/AGENTS.md`.
- **Only after a yes.** In a terminal you are asked. When an agent runs it, the request waits for you and names the
  sessions. The yes is for that command and that text: when a session went on in between, you are asked again.

**What comes back** is a proposal, and nothing uses it until you keep it. No session is shown it before that, unlike the
[candidates](concepts.md#memory-and-lessons) harness writes down by itself:

- **It quotes the session it comes from.** One whose quote is not in the digest is dropped and counted, and what it
  says about you or how you want work done has to quote you, not the agent. One session gives three at most.
- **What you keep** becomes a lesson or a memory; a memory names the session it comes from. An agent needs the
  message in which you said so (`--from M-n`), and one from before the proposal does not count. What you turn down
  does not come back.
- **A rule for everyone who works on the project** is not kept as yours alone: commit it to the repository.

`harness session distill --keep` remembers what is proposed without asking again. Old sessions hold web pages and
other people's words, and memories are read at the start of the sessions after, so look first unless you are sure.

`harness distill`, without `session`, is something else: the [pilot that learns from questions](question-distillation/pilot.md),
which is off until an operator sets it up.

## Forgetting one

```sh
harness session forget 3f2a91c0      # what harness has of it: the record and its links
harness session forget --imported    # every session an import added and nobody went on with since
```

This is yours to run; an agent is refused. The tools' own files stay, so the next import brings the session back
while its tool still has it. When harness keeps something the tool no longer has, be it the transcript of a subagent,
that may be the last copy, and you are asked in the terminal first. Proposals drawn from the session go with it. What
you kept of them is yours, and stays.

## What was verified for each tool

*Read here* means: the sessions on the author's Mac were read by the real binary, and the numbers held against a
separate script that shares no code with harness. Every tool also has a made-up session in
`rust/tests/session_import.rs`, in the shape seen in the real ones. On Linux only the made-up ones were run.

| Tool | Where its sessions are | harness keeps | Read here |
|---|---|---|---|
| Claude Code | `~/.claude/projects`, or `CLAUDE_CONFIG_DIR` | the transcript, and the subagents' | hundreds, 2.1.286 to 2.1.355 among them |
| Codex | `~/.codex/sessions` and `~/.codex/archived_sessions`, or `CODEX_HOME`; packed ones too (`.jsonl.zst`) | the transcript | hundreds, 0.178 to 0.180 among them |
| Qoder | `~/.qoder/projects` | the transcript, and the subagents' | hundreds, 1.1.57 to 1.1.69 among them |
| Trae CLI | `~/.trae/cli/sessions` | the transcript | hundreds, 0.219 to 0.226 among them |
| WorkBuddy | `~/.workbuddy/projects` | the transcript | over ten, beside app 5.13.2 |
| Cursor | `~/.cursor/projects/*/agent-transcripts` | the transcript | dozens, beside app 3.36.4 |
| dsh | `~/.dsh/sessions` | the transcript | three, of its format 3 |
| ZCode | `~/.zcode/cli/db/db.sqlite` | the record only | hundreds, beside app 4.2.1 |
| Grok Build | `~/.grok/agent-host-daemon/sessions` | the record only | over a hundred, beside 1.0.116 |
| Hermes | `~/.hermes/state.db` | the record only | one, of schema 16 |

- **Codex sessions you archived** were read in the made-up form only: the Mac has none.
- **Cursor** writes neither the directory nor the time into a transcript. The directory is taken from Grok Build's
  list when that took the session over. Otherwise it is worked out from the name Cursor gives the project's folder,
  when a directory of that name is still there, and the time is the file's.
- **ZCode and Hermes** are asked through the `sqlite3` program of your machine, for reading only. Without it
  harness says so and goes on with the others. Where a tool that was cut off left its log (`-wal`) beside the database,
  SQLite puts the index it needs to read that (`-shm`) there too.
- **Sessions a tool marked as deleted** (ZCode) are left out.
- **Not read:** every other tool. When harness finds one it knows, the import names it.

Distilling was run with the real clients, Claude Code 2.1.288 to 2.1.358 and Codex 0.180.0, against a stand-in for their
providers: nothing went out before the yes, and then one request. No hook and no MCP server was started, and the only
tool in it was the one Codex keeps. How good the proposals of a real model are has not been tried.

The tools may change how they write. What harness can no longer read shows in the import's count, with the reason.

## What it holds

A transcript holds whatever was said in the session, a password you pasted included. The links and the records are
in the engineer home, which only you can read, and are never committed. An agent that runs as you can read them,
as it can the tools' own files.
