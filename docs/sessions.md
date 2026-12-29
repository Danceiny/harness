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

The installer counts them, for ten seconds at most, and names the command. Nothing comes in until you run it, and
nothing is sent anywhere.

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
without what looks like a secret: a key, a password, an e-mail address, a payment card, a mobile or identity number
of mainland China. That is a net, not a proof: read the goal before you commit the record. A session of another
repository is refused, with the command that works from here.

## Forgetting one

```sh
harness session forget 3f2a91c0      # what harness has of it: the record and its links
harness session forget --imported    # every session an import added and nobody went on with since
```

This is yours to run; an agent is refused. The tools' own files stay, so the next import brings the session back
while its tool still has it. When harness keeps something the tool no longer has, be it the transcript of a subagent,
that may be the last copy, and you are asked in the terminal first.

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

The tools may change how they write. What harness can no longer read shows in the import's count, with the reason.

## What it holds

A transcript holds whatever was said in the session, a password you pasted included. The links and the records are
in the engineer home, which only you can read, and are never committed. An agent that runs as you can read them,
as it can the tools' own files.
