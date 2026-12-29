# Plan: knowledge that follows you across tools and machines

[简体中文](memory-sync-plan.zh-CN.md)

**Status: a plan. Of the [phases](#phases), the first three are built; the second and third have not met their checks.** It aims at three things: knowledge
accumulates by itself, every agent tool gets it, and machines on one local network pass it on directly.

## What exists today

| Need | Today | Missing |
|---|---|---|
| One store for all tools | Memory and lessons are files in the engineer home; Claude Code and Codex get them at the start of a session ([concepts](concepts.md#memory-and-lessons)) | Tools without hooks only get them when the model follows its instructions |
| Accumulation | The agent writes with `harness memory add` and `harness lesson add`; switched on, harness also [writes candidates](concepts.md#memory-and-lessons); asked to, a model [proposes from past sessions](sessions.md#what-they-are-worth-remembering) | Nothing by itself from a conversation, beyond corrections and checks |
| Another machine | `harness exchange sync` through a private git repository, to give things to other engineers | Nothing runs by itself; no direct connection; not made for one person's two machines |

## Accumulating by itself

harness writes **candidates**, without a question each time, after the human has switched this on once.

| Signal | What harness can see | Candidate |
|---|---|---|
| The human corrects the agent | The message is already logged and sorted as personal feedback | A memory, linked to that message |
| A check fails and later passes on the same task | Both runs are in the evidence | A lesson, linked to the task |
| A session ends (not built) | Only where the tool has a hook or a readable transcript | Optional extraction by the fast tier; off by default, because it costs money and can be wrong |

Rules for a candidate:

- It is shown to agents as unconfirmed, within its own small budget in the brief.
- It is confirmed when the same thing happens again, or when the human says so. Unused, it expires.
- It never becomes a Definition of Done item and is never given to another engineer before it is confirmed.
- Text that looks like a secret is not stored. Requirements for everybody on a project still go into Git
  ([shared rules](concepts.md#shared-rules)).

The first two signals need no model call of harness's own.

## Every tool

A tool can only be given what it has a way to take. There are three ways, strongest first:

| Way | What it gives | Where |
|---|---|---|
| Hooks | The brief is put into the session; the model cannot skip it | Tools with a hook system |
| A local MCP server in the binary | The model can search and add candidates | Tools that speak MCP and have no usable hook |
| Skill and `AGENTS.md` | The model is told to run `harness brief` | Everything else |

The second way is new. The [levels](integrations.md) stay as honest as they are now: a tool moves up only
after a live session was recorded with it. "Every tool" means every tool on the list can read and write,
not that every tool is forced to.

## Syncing on the local network

**Two circles, with different rules.**

| | My devices | Teammates |
|---|---|---|
| What goes over | Everything, preferences too | Only what was shared with them |
| When | By itself | By itself once shared; skills still wait for a yes on the receiving side |
| Kept as | Mine | Somebody else's, never replacing mine |

- **Pairing** is done once, by a human at both terminals comparing a short code. Each device has its own
  signing key. An unpaired machine gets nothing, and discovery announces a random id, not a name.
- **Finding and talking**: multicast DNS on the local network, then an encrypted connection that both sides
  authenticate with the paired keys.
- **Data**: each device appends to its own signed, hash-chained log and writes no other. Two devices swap
  the heads of the logs they hold and send what the other lacks. A withdrawal is a new entry. Two edits of
  one memory on two of my devices keep the later one, and say that there was another.
- **The process**: a listener the human starts, off until then. A laptop that was away catches up when the
  other side's listener is reachable again.
- **Reuse**: what may be taken in, and the bounds on it, come from the existing exchange. The git repository
  stays as the way across networks.

Candidate libraries, not yet evaluated: `ed25519-dalek` for signatures, `snow` for the encrypted
connection, `mdns-sd` for discovery. Each adds to the size of the one binary.

**What was built differs.** A human types a one-time code instead of comparing one. Finding is a broadcast question
of harness's own, not multicast DNS. Instead of signed hash-chained logs, two machines of one person swap their records
and the later change wins; the encrypted link says who is speaking. Signed messages are left to the
[team network plan](team-network-plan.md), where the other side is somebody else. `snow` is the one library added. How to use it:
[your own machines](concepts.md#your-own-machines).

## Why not a blockchain

A chain solves agreement between parties that write to the same record and do not trust each other. Here
each device writes only its own log, so there is nothing to agree on. The signed, hash-chained log already
shows tampering. A chain would also need nodes that stay up, and it cannot forget, which clashes with
withdrawing and deleting personal knowledge.

## What this changes in today's promises

- **"No daemon."** The listener is one. It is opt-in, and everything else keeps working without it.
- **"Memory on the human's word."** One standing yes replaces a yes per item, and only for candidates.
- **More text in front of agents.** A paired device that is taken over can send instructions. Removing a
  device stops new ones; it cannot erase what was already sent either way.

## Phases

Each is its own pull request or a few, and is done only when its check has been run.

| Phase | Builds | Done when |
|---|---|---|
| 1 | Candidates from corrections and from failed-then-passed checks | A correction made in Claude Code is in the next Codex session's brief, and the human typed no command after switching it on (built; tested through the hooks, no live session) |
| 2 | The MCP server | Three named tools without hooks read and add in a live session (built and tested with a client library; no live tool yet) |
| 3 | Pairing and sync between my devices | Two real machines on one network converge after one was offline; a withdrawal arrives; an unpaired machine gets nothing (built and tested between two homes on one machine; no two real machines yet) |
| 4 | Sharing to teammates by itself: git stays the long-term store, and the [team network plan](team-network-plan.md#announcements) announces changes so that members sync | What one member shares reaches a teammate without that teammate running `harness exchange sync`, and `harness memory shared` and `harness lesson shared` report it (built; tested between two homes on one machine) |

## Decisions for the owner

| Question | Recommendation |
|---|---|
| Is an opt-in background listener acceptable? | Yes, off by default |
| Are candidates used before anybody confirms them? | Yes, marked unconfirmed, never as a gate |
| Does a teammate's shared knowledge apply without a yes on my side? | Yes for text, after pairing; skills keep the yes |
