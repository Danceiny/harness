# Plan: a network for a small team working apart

[简体中文](team-network-plan.zh-CN.md)

**Status: built; how far each of the [phases](#phases) was tested is noted there. Usage: [team network](team-network.md).** Tracked in [#549](https://github.com/Danceiny/harness/issues/549).
A small team whose members work on separate machines, in separate places, gets one network between them.
Members talk to each other directly where they can. One small server helps them find each other, relays
when a direct path fails, and holds what waits for a member who is offline. The network carries what matters
now, such as asks and announcements. What is kept for long stays in git.

## What exists today

| Need | Today | Missing |
|---|---|---|
| Asks between engineers | `harness ask send --channel engineer` and `harness ask reply` through `inbox/peer.jsonl` | Only between engineers on one machine |
| Team progress | `harness summary export` and `harness summary merge` ([summaries](concepts.md#team-progress-summaries-across-machines)) | Somebody carries the files by hand |
| Lasting knowledge | `harness exchange sync` through a private git repository ([another machine](concepts.md#on-another-machine)) | Others learn of a change only at their next sync |
| Announcements | Nothing in harness | A way to tell the team something that holds for a while |
| Handing a task on | `harness task transfer` on one machine; `harness task export` and `harness task import` across machines | An import is a copy, and both copies can go on |
| Shared follow-up facts | `harness followup serve` ([team follow-up](followup-team.md)) | Whoever deploys it writes the transport |
| A link between machines | `harness peer serve` between one person's own machines ([your own machines](concepts.md#your-own-machines)) | Local network only; made for one person, so everything goes over |
| Messages and private network access | Nothing in harness | Both |

## The shape

```text
  member A  <────────── direct ──────────>  member B
      │                                        │
      └──────────>  small server  <────────────┘
                    finding, relay, offline mailbox,
                    follow-up service
```

Each member's machine joins a private overlay network run by EasyTier. harness speaks over that network with
the encrypted link `harness peer serve` already has, adapted for a team. The server is a helper on that
network and is not where the team's work lives. One setup command on the server and one on each member's
machine bring all of this up.

### How a message travels

1. The other member is online and a direct path exists: it goes straight there.
2. The other member is online and no direct path exists: the overlay network relays it through the server.
3. The other member is offline, or does not listen: the message stays in the sender's outbox, and a sealed
   copy is left in the server's mailbox for that member to fetch.
4. The server is down: members who can still reach each other go on talking. Everything else waits in the
   outbox until the other member or the server can be reached.

A message leaves the outbox when the receiver's signed receipt arrives. The same message can arrive by two
paths, so each carries an id, and the receiver takes in an id from one sender once. Ids are remembered for
longer than a message may wait in the mailbox.

### Choosing the network

| Way | What it gives | What it costs |
|---|---|---|
| An overlay network beside harness: Headscale with Tailscale clients, EasyTier or Nebula | NAT traversal, relay and encryption that others maintain; each machine gets a stable private address; harness only speaks to those addresses | One more component on every member's machine and on the server |
| A peer-to-peer library in the binary, such as iroh | Nothing more to install on a member's machine | A larger binary; a relay still has to run somewhere; whether it builds with Rust 1.85 is unchecked |
| Growing the local-network link of `harness peer serve` alone | One codebase, no outside tool | NAT traversal and relay would be written here, the most expensive of the three |

The choice is the first, with the link of `harness peer serve` carried over it. EasyTier is the overlay
harness sets up, because its documentation describes what a one-step setup needs:

- It runs without a TUN device, so a member's machine needs no administrator rights.
- It needs no domain name or certificate on the server, only a reachable address and port.
- Each member can join with a credential of their own that expires and can be revoked, without learning the
  network's main secret.
- Inbound traffic can be limited to listed ports, and outbound traffic goes through a local SOCKS5 proxy.
- Releases are published for macOS and Linux on x86-64 and ARM.

EasyTier 2.7.2 was run with harness on three real machines, each on its own network: a server and two members
behind NAT. The two members connected directly, kept talking after the server stopped, and could not reach each
other's other local ports. What else was tried is under [phases](#phases).
Headscale with Tailscale clients in userspace mode remains the fallback. The overlay sits behind a small
interface of harness's own, so that change touches the setup and not the messages.

EasyTier is licensed under LGPL-3.0. harness downloads a pinned release from EasyTier's own releases and runs
it as a separate program. It is not linked into or shipped inside the harness binary.

### Adapting the peer link

[peer.rs](../rust/src/peer.rs) is split in two: the link, which both circles use, and the sync between one's
own machines, which stays as it is.

| Part of `peer.rs` | Today | For the team |
|---|---|---|
| Frames and `Link` | Noise over TCP, at most 8 MiB | Reused, with room for 16 MiB to carry a task bundle |
| `shake` | Always uses the key in `peers/identity.json` | Takes the key to use; the team uses its own, and the handshake is bound to the team's id |
| Connection kinds | `harness-peer-1 pair` and `sync` | New kinds under `harness-team-1` for joining, delivering and fetching; the team port answers only these |
| `known` | The keys in `peers/paired.json` | The keys on the current roster |
| `dial` | Connects straight to an address | Connects through EasyTier's local SOCKS5 proxy to the member's overlay address |
| `discover` | A broadcast question on the local network | Not used; addresses come from the roster |
| `serve` | Listens on every interface, port 47391 | Listens on a team port bound to `127.0.0.1`, which only EasyTier reaches from outside |
| `serve_on` | Answers one connection at a time | Answers a bounded number at once, so one slow member does not hold up the rest |
| `records` and `apply` | Swap all memory and lessons | Never reachable from the team port |

The team port is separate from port 47391, and EasyTier's inbound allow list holds only the team port. One's
own machines keep their local-network sync as before. A listener started for the team opens port 47391 only
when the human has also asked for that sync.

### One-step setup

Each step is one command, run by a human in their own terminal. The commands are in [team network](team-network.md).

**On the server**, the owner runs the server setup with the server's public address. It:

1. Downloads the pinned EasyTier release and checks its SHA-256 against the value compiled into harness.
2. Creates the network's main secret and a fixed key for the server, and writes EasyTier's configuration.
3. Starts EasyTier and the mailbox as a system service that comes back after a reboot.
4. Prints a one-time claim for the owner's machine.

The owner joins with the claim on their own machine, using the same join command as any member. That machine
makes the key that signs the roster and keeps it. The server never holds that key.

**To invite**, the owner names the new member and gets one invitation string. It holds the server's address
and pinned key, the owner's key, the member's name and overlay address, an EasyTier credential and a one-time
secret. It works once and expires after 24 hours. The owner's machine asks the server for that credential
with a signed request.

**On the member's machine**, the member runs the join command with that string. It shows what will be
installed and asks once, then:

1. Downloads and checks EasyTier in the same way.
2. Makes this machine's team keys.
3. Starts EasyTier without a TUN device and joins the overlay network.
4. Proves the one-time secret to the owner's machine, which signs the new member into the roster. If the
   owner is offline, the request waits on the server and is signed when the owner's listener next runs.
5. Registers the listener as a user service, with `launchd` on macOS and `systemd --user` on Linux, so it
   starts at login. The listener starts and watches EasyTier.
6. Reports whether the server and the other members were reached, and whether each path is direct or relayed.

Rules for the setup:

- Secrets go into files only the user can read, never onto a command line.
- EasyTier's management port listens on `127.0.0.1` only, and the server relays only this team's network.
- Inbound UDP is closed, and inbound TCP is open only on the team port.
- The local SOCKS5 proxy has no password, so other programs on the same machine can reach the overlay
  network. harness still admits only keys on the roster.
- EasyTier credentials expire. The server issues a fresh one to a member on a valid roster before the old one
  runs out.
- Running setup again repairs what is missing and changes nothing that works. A failed step undoes what that
  run created.
- Leaving stops the service and removes the files setup created. Removing a member revokes their EasyTier
  credential and signs a new roster in one step.
- The server's firewall or cloud security group must let EasyTier's port through. Setup checks this and says
  which port to open.

## Identity and trust

- **Keys.** Each member's machine makes its own keys: one for the encrypted link and one for signing.
  They are kept where an agent may not write, as the keys under `peers/` are. The team keys are separate
  from those of one's own machines, and a teammate's key never opens the sync between one's own machines.
- **Signed messages.** The sender signs every message, and the receiver checks the signature. A relay or a
  mailbox cannot change who sent what. The signature covers the team, the sender, the receiver, the id,
  the kind and the content, so a message cannot be moved to another receiver or another team.
- **The roster.** The team's owner signs a list of members: name, keys, address and organization. It has a
  version and an expiry. Members keep the newest one they have seen and refuse an older one. While the
  server is down, members still recognize each other by that copy.
- **Joining.** The human decides, in their own terminal, as for `harness exchange join`, through the
  [one-step setup](#one-step-setup). The invitation fixes the owner's key, and the new member's keys are
  added to the next roster.
- **Removing a member.** The owner signs a new roster without them. A member who is offline keeps trusting
  the old roster until the new one arrives or the old one expires. That window is the roster's lifetime.
  What the removed member already received cannot be taken back.
- **Sealed for the receiver.** What waits on the server is encrypted to the receiver's key. The server sees
  who sent to whom, when and how large, and not the content. Something for the whole team is sealed once
  for each member, which is affordable at about ten.
- **Organization.** The organization is read from the roster, never from the message. The existing refusal
  between organizations holds across machines.

Signatures use `ed25519-dalek`. Sealing uses the one-way pattern of the `snow` library already in the binary.

## The server

The server runs three things:

- EasyTier's admin node, which coordinates and relays the overlay network and issues members' credentials.
- An offline mailbox, kept as files. An entry is deleted when its receiver confirms it or when it expires.
  For each member, only the newest progress summary is kept.
- The follow-up service.

It holds no task records, no evidence store and no authorizations. Losing the server loses only what was
waiting in the mailbox, and senders still have that in their outboxes.

The target is one core and 512 MB of memory for a team of about ten. These are starting values to be
measured, not results:

| Limit | Starting value |
|---|---|
| One message | 64 KiB |
| One task bundle | 8 MiB, as one sync between one's own machines |
| Waiting in the mailbox for one member | 64 MiB |
| How long an entry waits | 14 days |
| Sending rate for one member | 60 messages a minute |

Over a limit, the sender is told and the message stays in the outbox.

## The member's machine

- **Hooks stay off the network.** A hook only reads what has already arrived.
- **Outbox.** What is to be sent is written to a local outbox first. The work goes on whether or not anyone
  is reachable.
- **Listener.** Receiving directly needs a listener. Joining a team starts it, and it is off on every machine
  that has not joined. It is the same process as `harness peer serve`, with the team part on its own port.
- **Without a listener.** A member who turns the listener off connects out to the server to send and fetch,
  when asked or on a schedule the human sets. EasyTier runs only for the length of that exchange.
- **What comes in is data.** Names are made safe, lengths are bounded, unknown kinds are dropped, and the
  content is marked as coming from that member.
- **What goes out is checked.** The scan of [sensitive.rs](../rust/src/sensitive.rs) runs before sending. A
  finding stops the message and names where it is, never what it is.
- **Authority stays home.** No message grants, approves or denies anything on another machine. Authorization
  requests and grants are not carried. A progress summary keeps the read-only list of pending decisions it
  has today.

## What the team does with it

### Asks and replies

An ask to `@name` goes to that member and lands in their `inbox/peer.jsonl`, where `harness brief` already
shows peer asks ([asks.rs](../rust/src/asks.rs)).

- An ask is known by its sender and its id together, since two machines may use the same id.
- Only the member it was sent to can reply.
- `harness ask withdraw` reaches the receiver too. A withdrawal that arrives before its ask is kept, and the
  ask is then not shown.
- The sender sees whether an ask is still in the outbox, waiting on the server, or received.

### Team progress

A member who switches publishing on sends their `harness.team.summary/v1` ([summary.rs](../rust/src/summary.rs)).
Online members swap summaries directly, and the server keeps each member's newest for those who come later.
Each machine merges what it holds with the rules of `harness summary merge`.

- The summary must name the member who signed it.
- Stale sources stay marked, and nothing is counted per person for ranking.
- Switching publishing off removes the copy on the server and tells the others to drop theirs.

### Announcements

An announcement tells the whole team something that holds for a while: a release freeze, an outage, a change
of plan.

- It has a title, a short text and an expiry, and it disappears when it expires or its sender withdraws it.
- A member who was offline receives the announcements that still hold.
- It is shown to the human and, marked as that member's, in a small part of the brief. It is never a gate.
- An agent that sends one goes through the `external-message` authorization ([authorization](authorization.md)).

Memory, lessons, playbooks and skills stay in the git repository of [exchange.rs](../rust/src/exchange.rs),
which remains their long-term store. The network only says that something new is there: after a member's
`harness exchange sync` pushed a change, the members it concerns get a notice naming that commit. A member
who has switched this on then syncs from git. The notice carries none of the content.

### Handing a task on

A transfer to `@name` uses the task bundle of [bundle.rs](../rust/src/bundle.rs).

1. The sender offers the task. The offer names the task, its title and the bundle's digest. From here the
   sender's copy is frozen.
2. The receiver's human says yes or no.
3. On yes, the bundle is sent, directly where possible, and imported. The import either writes all of it or
   nothing.
4. The receiver signs a receipt. The sender then releases the task and keeps a note of where it went.

A no, or a cancellation before the bundle was sent, unfreezes the sender's copy. Once the bundle has been
sent, only the receiver's receipt or refusal ends the freeze. If the receiver never answers, the sender's
human decides and is told that two copies may result. The code itself still travels through the project's
git remote, and the offer says which commit it expects.

### Shared follow-up facts

This stays on the server, because review and the access policy need one fixed, trusted place. The server
checks the member's signature and a one-time value against replay, then runs `harness followup serve` in a
clean environment with that member as `HARNESS_TEAM_PRINCIPAL` ([followup_team.rs](../rust/src/followup_team.rs)).
The member's side provides the transport that `team-client.json` names. The policy file is still the
operator's.

### Messages

Members can write to one member or to a team channel.

- A message is plain text of at most 4,000 characters. Each machine keeps 30 days of them.
- The team channel is merged from each sender's signed log. Order between senders follows their clocks and
  is only approximate.
- By default messages are for the human. They are not put into an agent's brief.
- An agent that sends one goes through the `external-message` authorization ([authorization](authorization.md)),
  with the receiver as its scope.

### Reaching other services

The same overlay network can carry other traffic between members. By default only the team port is open.
Any other service, such as a staging site or a build machine, is opened by naming it and who may reach it.
Its traffic goes through the team link, so the team port stays the only one open and the offering machine checks each connection against the roster. On the
machines that use it, harness forwards a local port to it, since there is no TUN device. Adding or removing a
member changes the roster and the overlay network together.

## What this changes in today's promises

- **"No daemon."** The listener is one, and the server is another. Both are opt-in, and everything else keeps
  working without them.
- **"One binary."** EasyTier is a separate program. harness downloads and runs it only when a human sets up
  or joins a team, and nothing outside this network needs it.
- **More text in front of agents.** A teammate's machine that is taken over can send asks and announcements.
  Removing the member stops new ones.

## Phases

Each is its own pull request or a few, and is done only when its check has been run.

| Phase | Builds | Done when |
|---|---|---|
| 1 | One-step setup, the adapted peer link, roster, signed messages, deduplication, asks and replies | A server and two real machines on different networks are set up with one command each, without administrator rights on the members' machines; the two exchange an ask and its reply over a direct path; with the server stopped, the two still exchange one while both are online; a machine not on the roster is refused; a teammate cannot reach the sync between one's own machines or any other local port; a repeated message shows once; leaving removes what setup created |
| 2 | Offline mailbox and resending from the outbox | An ask sent to a member who is offline arrives after that member returns; the server's files do not contain its text; a full mailbox is reported and nothing is lost |
| 3 | Team progress | Three members see one merged summary; a member who went offline shows as stale; a summary signed by another member than it names is refused |
| 4 | Announcements and the follow-up transport | An announcement reaches every member, including one who was offline, and disappears when it expires or is withdrawn; a notice of new content in the exchange repository leads to a sync, and no knowledge travels over the network; the cases of `tests/followup-team.py` pass over the network |
| 5 | Handing a task on | A task moves between two machines and only one copy can be worked on at any point, including when the connection breaks during the move |
| 6 | Messages | A direct message and a channel message arrive; neither is in the brief; an agent's message waits for authorization |
| 7 | Deployment notes for other services | A named service is reachable by the named members only, and a removed member reaches nothing |

All seven phases are built. `rust/tests/team.rs` runs their checks through the real binary between separate
homes on one machine, connected directly on `127.0.0.1`. `tests/followup-team-network.py` runs the cases of
`tests/followup-team.py` over the network.

On 2026-12-29 the network was run once by hand on three real machines on separate networks, with debug builds
of `e7b3649d` and temporary homes. The server was a Linux x86-64 VPS with a public address; the members were an
arm64 Mac and another Linux x86-64 VPS, both behind NAT. Every step ran without administrator rights.

- Setup and joining worked with one command each. The members reached each other directly at 240–310 ms. After a
  member restarted, the path went through the server for a while and then became direct again.
- An ask and its reply crossed between the members, and again after the server was stopped. An ask to an absent
  member waited sealed on the server and arrived when that member came back.
- Progress summaries, an announcement, a private and a channel message, a task transfer and an offered service
  crossed between the members. Other local ports of the other member and of the server could not be reached.
- After the server was restarted, the members reached it again. A third member, on the same Mac, was removed and
  dropped off the network.
- `harness team listen on` registered the listener with `launchd` on the Mac and `systemd --user` on the VPS. A
  listener killed on either was started again. `harness team leave` removed the service and what setup created.
- With two members, harness and EasyTier together held about 58 MiB on the server and 67 MiB on the Linux member.

Not yet run: notices of the exchange and the follow-up transport across real networks (both only on one
machine), the server itself as a service of the operating system, and a load test of the server's limits or of
a team of ten.

## Decisions for the owner

| Question | Recommendation |
|---|---|
| Which overlay network? | EasyTier, with Headscale as the fallback if phase 1 finds it wanting |
| Does a member's machine run a listener? | Yes once the human joins a team, started at login; off otherwise |
| How long is a roster valid? | 7 days, renewed by the owner |
| How long are messages kept? | 14 days on the server, 30 days on a member's machine |
| Do announcements appear in an agent's brief? | Yes, in a small part of it, marked with the sender |
| May agents read team messages? | No by default; the human may allow it for one member or channel |
