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
