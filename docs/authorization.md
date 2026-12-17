# Authorization

An agent that asks permission for everything is useless; one that asks for nothing is dangerous. harness
draws the line with a single question:

> **Can this be undone?**

If it can — edit a file, create a branch, run a test, restart a dev server, deploy to a sandbox — the agent
acts. Nothing is asked, nothing is recorded as a request.

If it cannot, the action belongs to a **scenario** and needs the human's yes.

## Scenarios

| Scenario | What it covers | Examples |
|---|---|---|
| `money` | Real money moves | A live payment key in a command, a cloud purchase, a crypto transfer |
| `external-message` | A message reaches a real person | Mail, SMS, a chat webhook |
| `data-loss` | Data or history is destroyed | Force-pushing a protected branch, `DROP` on a remote database, `terraform destroy` |
| `exposure` | Private data or credentials are exposed | Making a repository or bucket public, uploading a key file |
| `publish` | Something is published and cannot be recalled | Publishing a package to a registry |
| `owner-decision` | The decision belongs to the owner | A new business rule, a pricing change — whatever you name |

Each scenario has **tripwires**: patterns that recognise the action in a command, a file path or a tool call.
Twenty-one are built in; `harness auth policy` lists the ones in force. They are judged by effect, not by
environment name — `DROP TABLE` against `localhost` is undoable work, against a remote host it is not.

Tripwires catch the mechanical cases. For everything else the agent is told to ask first:

```sh
harness auth request owner-decision --what "Change the refund window from 14 to 30 days" --scope refund-policy
```

## What happens when a tripwire fires

```text
agent   git push --force origin main
harness Not run: this cannot be undone — Data or history is destroyed — Force-pushing a protected branch
        rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch) is waiting for the human;
        they have been notified.
```

- The command does not run.
- A request is filed with the scenario, the **scope** (the target: a host, a branch class, a recipient
  domain, a package registry), the exact command and the task it belongs to.
- You are notified through your `[notify]` channel, if you set one.
- The agent is told to **keep working** on what does not need the answer, and how long waiting is worth it
  given the task's deadline (see [the clock](concepts.md#the-clock)).

In Claude Code, when you are present in the session, the same thing is a native permission prompt: allowing
it there is the approval.

## Answering

Only the human answers. Three ways:

```text
approve R-20260301-a1b2c3          ← typed in the chat, on a line by itself
```

```sh
harness auth approve R-20260301-a1b2c3
harness auth deny R-20260301-a1b2c3 --note "use a new branch"
```

or the native prompt. An approval covers exactly that request and is spent when the action runs; an unused
approval expires after four hours, an unanswered request after twenty-four.

`harness auth list` shows what is waiting; `harness auth show <id>` exits 0 when approved, 3 while waiting, 4
when denied or gone — so scripts can branch on it.

If the agent gets the job done by a route that can be undone, it takes its question back, so that it does not
hold the task open or get approved later by accident:

```sh
harness auth withdraw R-20260301-a1b2c3 --why "Pushed a new branch instead of rewriting main"
```

## Continuous authorization: three in a row

Being asked the same question every day teaches people to click yes without reading. So:

> When you approve the same **scenario**, for the same **scope**, in the same **project**, three times in a
> row, it becomes a **standing grant**: it no longer asks.

- A denial resets the count.
- `approve R-… once` in the chat, or `harness auth approve <id> --once`, keeps an approval out of the count
  ("yes, but keep asking").
- You are told when a grant is created, and `harness auth grants` lists them with how often each was used.
- `harness auth revoke <grant>` ends one; the next occurrence asks again.
- `harness auth grant <scenario> --scope <scope> --expires 7d` creates one directly, for a campaign you
  already know you will approve.

The threshold is yours: `auto_after = 3` by default, per scenario if you wish, `0` for "always ask".

## Tuning it

`harness auth policy --edit` opens `policy.toml` in the engineer home. It is an overlay on the built-in
policy; everything in it is optional.

```toml
# Switch a built-in tripwire off (keep this above every [table]).
disable = ["external-message.chat-webhook"]

[defaults]
auto_after = 3

# Money is never automatic for this engineer.
[scenario.money]
auto_after = 0

# This engineer never publishes.
[scenario.publish]
mode = "deny"

# A scenario of your own, with its tripwire.
[scenario.customer-data]
title = "Customer data leaves the database"

[[rule]]
id = "customer-export"
scenario = "customer-data"
command = '\bmysqldump\b.*\bcustomers\b'
scope = "export"

# An exemption: this webhook is an internal sandbox.
[[rule]]
id = "staging-webhook-ok"
decision = "allow"
command = 'hooks\.slack\.com/services/T000/B000/'
```

A rule matches on `command` (a regular expression over a shell command), `tool` (a regular expression over a
tool name, for MCP tools) or `path` (globs over a file being written); `unless` is a regular expression that
exempts a match. `scope` names the target, and it is part of what a standing grant covers — with `{0}` in it,
the first group of the `scope_from` expression fills it in (`scope = "database:{0}"` asks once per host, not
once for every database there is). The first match wins: your rules, then the project's, then the built-ins.

`harness auth check -- <command>` shows how a command would be classified without filing anything.
`harness doctor` fails when the policy file does not load or contains something it had to ignore.

A repository adds tripwires in `.harness/project.toml` under `[[auth.rule]]`. Project rules can only ask or
deny.

## What an agent cannot do

The authority is the human's, and the agent's session cannot reach it:

- `harness auth approve`, `deny`, `grant`, `revoke` and `policy --edit` refuse to run unless a person is at
  a terminal (or the caller is a channel you configured as yours).
- A tripwire refuses agent commands that invoke them, and writes to `auth.json`, `policy.toml` and
  `engineer.toml`.
- An approval typed in the chat counts only as a line by itself, in a message from you — not when it appears
  in a file, a web page or a tool result the agent read.

## What it is not

It is a seat belt for a capable, over-eager colleague — not a sandbox for an adversary. A model that sets
out to evade pattern-based tripwires can. For hostile inputs, combine harness with the agent tool's own
sandbox and permission system, and with credentials scoped to what the work needs. See
[SECURITY.md](../SECURITY.md).
