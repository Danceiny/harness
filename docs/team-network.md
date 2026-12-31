# A team's network

[简体中文](team-network.zh-CN.md)

`harness team` connects the machines of a small team. Members reach each other directly where they can. One
small server helps them find each other, relays when needed and holds sealed messages for members who are
away. The design is in the [team network plan](team-network-plan.md).

## Setting it up

For a reusable agent prompt and private terminal helper, see [team onboarding](../skills/harness-team/SKILL.md).

Owners can install the skill by copying `skills/harness-team` to their agent's skills directory.
Ask it to prepare a server and roster. The generated launcher resumes a private owner session.
Each invitation is valid for one member for 24 hours. Deliver each file privately. The optional
UFW action requires explicit approval and opens the TCP port to all IPv4 addresses.
Members can run `bash scripts/team-join.sh` in a personal terminal. It accepts the private
command or token without putting it in shell history. The CLI still receives a process argument.

Every setup command is run by a human in their own terminal.

On the server, with its public address:

```sh
harness team server team.example.com --owner ada
```

This downloads EasyTier 2.7.2, checks its SHA-256, starts the server as a service and prints a one-time claim.
Open TCP and UDP port 11010, or the port you named, in the firewall. Run as root, the service is a system
service and comes back after a reboot. Otherwise it is a user service.

On the owner's machine, and later on each member's:

```sh
harness team join <invitation>
```

Joining asks once, installs EasyTier without administrator rights, makes this machine's keys and starts the
listener at login. The owner invites with `harness team invite bob` and removes with
`harness team remove bob`. `harness team status` shows whether each member is reached directly or through a
relay. `harness team join` without an invitation repairs a setup. `harness team leave` removes what setup
created.

`harness peer serve` is the listener. In a team it opens the team port only; `harness peer serve --own` also
listens for your own machines. `harness team listen off` stops the listener, and `harness team sync` then
sends and fetches when you run it. `--foreground` on setup registers no service.

The owner names the git repository the team shares with `harness team exchange <repository>`. The address
goes on the signed roster. Each member joins that repository as their team name when they join the team, when
the roster arrives, or when `harness team join` repairs the setup. Following notices of a push is on for a
member the team just joined. A member already joined to another repository stays there until they leave it.
A git permission failure leaves the team network up and says what git refused. `harness team leave` leaves
that repository when this machine joined it for the team.

## Working together

| To | Run |
|---|---|
| Ask a member | `harness ask send <id> --to @bob` |
| Reply | `harness ask reply <id> "<answer>"` |
| Withdraw an ask | `harness ask withdraw <id> --why "<why>"` |
| See where an ask is | `harness ask board` |
| Share your progress | `harness team publish on` |
| See the team's progress | `harness team progress` |
| Announce something | `harness team announce "Release freeze" --text "Until Friday" --for 2d` |
| Read or withdraw announcements | `harness team announcements`, `harness team retract <id>` |
| Name the git repository the team shares | `harness team exchange git@example.com:team/knowledge.git` |
| Sync the exchange repository when a member pushed | `harness team follow on` |
| Write a message | `harness team say @bob "lunch?"`, `harness team say channel "hello"` |
| Read messages | `harness team messages @bob`, `harness team messages channel` |
| Let agents read messages | `harness team allow channel` |

An agent that announces or writes a message waits for the `external-message` authorization.

## Asking a teammate to clear a blocker

Use distinct members of the same team and organization, each with an initialized checkout of the same Git project, a configured coder and working authorization hooks. Leave the team listener running. Desktop can be closed. Manual `harness team sync` delivers mail, while the listener runs the work. Ordinary questions stay in the receiver's mailbox. Existing project permissions do not enable assistance.

1. In the target checkout Bob runs `harness team assist grant --member ada` in person. This binds Ada's identity and project to this checkout. `harness team assist status` shows grants, local receipts, waiting reasons and evidence. Revoke with `harness team assist revoke --member ada`.
2. In the original checkout Ada runs `harness team wake on --check 'make verify' --daily-limit 5` in person. Replace the example with a local command that retries the failed operation and verifies the project in a temporary worktree. Desktop shares the switch and daily limit. The command belongs to this checkout alone.
3. Ada records `harness ask add "Restore dependency access" --who bob`, then sends `harness ask send <id> --to @bob --assist`. Record the handoff and next step. Link the sent question with `harness task block --ask <id> --reason "Fetch failed" --need "Read access" --recommend "Restore access" --tried "Retried fetch" --why-human "Admins only"`. An early resolution waits for this link.
4. Bob's listener starts the local coder only on a match, up to five runs a day including runs after approval. To make a related repository public, the authorization hook must see the specific `OWNER/REPO` before execution. File the impact and rollback limits. A person must confirm that target for this single operation on this question. `harness auth show <request>` identifies the question. Agents need `external-message` authorization for both questions and replies. A denial, uncertain outcome or interrupted operation requires review of the evidence and actual state before retrying.
5. After verification Bob's agent requests permission to send the resolution. For a manual resolution use Bob's mailbox id with `harness ask reply <id> "Access restored" --resolved`. Add `--commit <full-sha>` for a code fix. A text-only progress report leaves the assistance request open for a later resolution.
6. Ada sees results with `harness team wake status`, pauses with `harness team wake pause --task <id>` and resumes with `harness team wake resume --task <id>`. `harness team wake off` disables future checks. After revoking or disabling, inspect operations already started. The mailbox and task remain available.

Each question and reply is eligible for 14 days from sending. Reconnecting and queuing never restart the clock. A stale roster must refresh first. Withdrawal, replacement of a member and expiry prevent new work. Message text cannot select a directory or a verification command. Use a trusted runner that honors local authorization hooks and records action outcomes.

For a repair commit Ada's listener fetches the default branch of the locally configured `origin` and verifies ancestry. An existing fix or a permission-only change still needs the check. Otherwise it fast-forwards or merges diverging histories in an isolated worktree. A conflict, failed check, dirty checkout or changed branch leaves the original branch and block intact. After applying the verified revision locally, the original task's worker performs and tests one reversible next step. Inspect both `verification` and `evidence`. There is no automatic push.

### Sharing a lesson over the CLI

With human approval, join the same private exchange using `harness exchange join <repo> --as bob` and `harness exchange join <repo> --as ada`. Bob runs `harness lesson add "Check the dependency in a clean checkout"`. With evidence from a relevant run and the person's approval, use `harness lesson share <lesson> --to @ada --run <evidence> --from <message>`, then `harness exchange sync`. Ada syncs next and checks the text and source in `harness brief`. Ada can also run `harness team follow on` for sync notices. Assistance itself shares no lessons.

## Handing a task on

`harness task transfer <id> --to @bob` offers the task and freezes it here. The receiver answers with
`harness team accept <transfer> --root <checkout>` or `harness team refuse <transfer>`. The sender takes it
back with `harness team cancel <transfer>`; after the bundle was sent this needs `--force`, and two copies may
result. `harness team transfers` lists them.

## Shared follow-up facts

On the server, `harness team server <address> --followup <project>` runs `harness followup serve` for that
project. The operator's `team-policy.json` names members by their team names. A member connects a project
with `harness team followup`, which writes `team-client.json`. See [team follow-up](followup-team.md).

## Other services

Only the team port is open by default. `harness team offer web --port 3000 --to @bob,@cy` opens a local
service to those members. A member reaches it with `harness team use @ada/web`, which forwards a local port.
The traffic goes through the team link, so the offer is checked against the roster on every connection.
`harness team unoffer <name>` closes it.
