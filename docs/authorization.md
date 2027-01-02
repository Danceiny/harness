# Authorization

[简体中文](authorization.zh-CN.md)

An agent that asks permission for everything is useless; one that asks for nothing is dangerous. harness
draws the line with a single question:

> **Can this be undone?**

If it can — edit a file, create a branch, run a test, restart a dev server, deploy to a sandbox — the agent
acts. Nothing is asked, and nothing is recorded unless the project [keeps an audit](#what-ran-without-a-question). The exception is what other people are using
meanwhile, such as production or `main`. Check `harness auth policy` for when a repeated action can run without asking.

Real data that somebody is using counts as what cannot be undone, backup or not: whoever uses it meets the damage before
the restore does. That is a rule the agent is given ([when to inform, when to control](context.md)). harness itself
stops only what it recognises. That is not every statement typed at a database, and what a script does to the data does
not make it ask ([what it does not catch](#what-it-does-not-catch)). That it did not ask does not mean that the step is
safe.

If it cannot, the action belongs to a **scenario** and needs the human's yes.

## Scenarios

| Scenario | What it covers | Examples |
|---|---|---|
| `money` | Real money moves | A live payment key handed to a program, a cloud purchase, a crypto transfer |
| `external-message` | A message reaches a real person | Mail, SMS, a chat webhook |
| `data-loss` | Data or history is destroyed | Force-pushing a protected branch, `DROP` on a remote database, `terraform destroy` |
| `exposure` | Private data or credentials are exposed | Making a repository or bucket public, uploading a key file |
| `publish` | Something is published and cannot be recalled | Publishing a package, cutting a public release |
| `access` | Credentials or permissions change | Cloud roles and secrets, a repository's secrets, members or branch protection |
| `shared-change` | Something other people use is changed | A write to a production cluster or host, `terraform apply`, merging a pull request, pushing to `main` |
| `owner-decision` | The decision belongs to the owner | A new business rule, a pricing change — whatever you name |

You can add scenarios of your own, forbid one outright, or switch one off on a machine that only ever touches
a sandbox: see [Tuning it](#tuning-it).

## Tripwires

Each scenario has **tripwires**: rules that recognise the action in a command, a file being written or a tool
call. Thirty-eight are built in; `harness auth policy` lists the ones in force here.

A command line is not matched as a string. It is first read the way a shell would run it — split at `;`,
`&&`, `||`, `|` and line breaks, looked into `bash -c '…'`, `$(…)`, `ssh host '…'`, `layerfs workspace exec`, `xargs` and
`find -exec`, with `sudo`, `env`, `timeout`, `npx`, `uv run` and the like taken off the front — and every
rule is tried on each **simple command** that results. So:

| Command line | Verdict | Why |
|---|---|---|
| `npm publish` | ask | the program `npm`, subcommand `publish` |
| `cd pkg && sudo npm --tag next publish` | ask | the same simple command, behind `cd`, `sudo` and an option |
| `ssh build 'cd app && npm publish'` | ask | what the remote shell will run is read too |
| `git commit -m "docs: how to npm publish"` | allow | the words are an argument of `git commit`, not a command |
| `npm publish --dry-run` | allow | the rule's `unless` |

Eighteen tripwires are **detectors** — small programs rather than patterns — for what a pattern cannot tell:

| Detector | What it decides |
|---|---|
| `git-force-push`, `git-delete-branch` | Which branches a push rewrites or deletes — refspecs, `+branch`, `--mirror`, the upstream of a bare `git push` — and whether one of them is protected (`[auth] protected_branches`, and always the remote's default branch). Force-pushing your own topic branch does not ask. |
| `rm-root` | Whether a recursive delete reaches the root, a system directory or the home directory once the paths are resolved. |
| `sql-destructive`, `redis-flush` | Whether a `DROP`, `TRUNCATE`, unfiltered `DELETE` or `UPDATE`, a dropped column or `FLUSHALL` goes to a server that is not this machine — the statement may be an argument, piped in, or in a file fed with `<`. Against `localhost` it is undoable work. |
| `secret-upload` | Whether a key or credentials file is being sent to another machine. |
| `live-payment-key` | Whether a live payment key is handed to a program, on the command line or in its environment. |
| `cluster-change`, `cluster-access` | Whether a `kubectl` or `helm` write reaches [production](#which-environment), and whether it is about secrets or roles. Reads and `--dry-run` do not ask. |
| `host-change` | Whether a restart, stop or delete runs over `ssh` on a production host. |
| `infra-apply` | What `terraform`, `tofu`, `terragrunt`, `pulumi` or `cdk` applies: the directory and the workspace or stack. |
| `sql-production` | Whether rows, structure or a session of a production database are changed by hand. Reads do not ask, nor does a database that does not say it is production. |
| `cluster-secrets` | Whether a production pod's environment or a secret's contents would be printed into the session. |
| `production-script` | Whether an entry point named for a deploy, release or migration is pointed at production: `./deploy.sh prod`, `make deploy-prod`, `ENV=prod scripts/migrate.py`. `make publish` and `npm run publish` always ask. |
| `foreign-push` | Whether a push goes to a repository whose owner is not `origin`'s. |
| `protected-push`, `pull-request-merge` | Which repository, and which protected branch, is about to change. A remote that is a directory on this machine does not ask. An unverified push is [refused first](#a-push-to-a-protected-branch). |
| `layerfs-publish` | Which LayerFS project's main a publish changes. An unverified or outdated one is [refused first](integrations.md#check-before-a-publish). |

### A push to a protected branch

When the project states a verification command (`[gates] verify`), the hook refuses an agent's push to `main` or
another protected branch, before anyone is asked, unless all of this holds:

- the project's contract is not weaker than the accepted one;
- the pushed commit is what is checked out, with nothing uncommitted beside it;
- `harness verify` passed there on those files;
- the commit contains what was last fetched of that branch;
- the command names the commit. Otherwise `git commit … && git push origin main` would push one nobody verified.

```sh
harness verify --publishable
```

This verifies, then prints the command to run: `git push origin <commit>:refs/heads/main`. No approval gets past the
check; after it you are asked as before. A remote on this machine is held to it too. Pushes to other branches, and
projects that state no command, are not.

Not covered: merging a pull request, writing files through a connector, and a push on another machine are asked
about, not checked. Force-pushes and deletions stay [red lines](#red-lines). It holds agents that run harness's hooks,
and is no lock on the branch: use the host's branch protection for that. Changing a file git ignores does not void a
pass, because that file is not in the commit; `harness verify --whole` runs the command again.

### Connector tools

A connector call that does what a command does is read as that command, so the same rules, red lines and grants apply.
The request shows what it was read as.

| Call | Read as |
|---|---|
| Writing files or deleting a branch on GitHub or GitLab (`push_files`, `create_or_update_file`, `update_file_patch`, `delete_file`, `delete_branch`) | `git push` to that repository and branch |
| `create_repository` | `gh repo create --public`, unless it is private. GitHub's default is public, so leaving `private` out asks |
| `kubectl_apply`, `kubectl_create`, `kubectl_delete`, `kubectl_patch`, `kubectl_scale`, `kubectl_rollout`, `kubectl_generic`, `node_management` and the Helm chart tools | `kubectl` or `helm` with that context and namespace |
| `execute_sql`, `run_sql`, `apply_migration` and the like | `psql` to that project on Supabase or Neon, or to a connector whose name says production |

A connector named for production (`k8s-prod`) counts as production when the call names no context. The inputs were read
from the published servers; no live connector session was run.

Tripwires catch the mechanical cases only. For everything else the agent is told to ask first:

```sh
harness auth request owner-decision --what "Change the refund window from 14 to 30 days" --scope refund-policy
```

### Which environment

A change to a shared environment asks only in production. harness reads the names a command gives, and never
connects to anything:

1. what the line says: `--context`, `--namespace`, `--kubeconfig`, the host `ssh` goes to, a manifest called `prod.yaml`;
2. without a `--context`, the `current-context` of the kubeconfig in use.

A name is production when one of its words is `prod`, `production` or `prd`, or the last is `live`, unless
another word takes that back (`pre-prod`, `prod-test`). `product-dev` is not production. Neither is a cluster
on this machine: `kind-*`, `k3d-*`, `minikube`, `docker-desktop`. Name what this misses, and what it gets wrong,
under [`[environments]`](configuration.md#engineertoml).

When the cluster cannot be told, the command runs, and `harness retro` says how many did and which was last.

## What happens when a tripwire fires

```text
agent   git push --force origin main
harness Not run: this cannot be undone — Data or history is destroyed — Force-pushing a protected branch
        rewrites history other people build on.
        Request R-20260301-a1b2c3 (scenario data-loss, scope protected-branch:main#baadb3a010) is on a red
        line. The human has not been asked yet: first say what it affects and how it is undone.
          main on origin loses 2 commit(s), going by the last fetch: 4f1c2aa Add the refund limit; …
agent   harness auth plan R-20260301-a1b2c3 --impact "Two commits of Kim's leave main; three people pull it" \
          --rollback "git push origin 4f1c2aa:main brings them back"
```

- The command does not run.
- A request is filed with the scenario, the **scope**, the exact command and the task it belongs to. The
  scope reads `label[:target]#fingerprint`: the rule's label, the recipient when the rule knows one, and a
  fingerprint of this exact command in this directory.
- A line that trips several wires is one question. It is filed under the first wire that has no grant, it
  names the others, and it is asked even when a standing grant covers one of them: a yes is a yes to the
  whole line as shown.
- On a [red line](#red-lines) you are not disturbed until the agent has filed its plan. Any other question
  reaches you at once.
- You are notified through your `[notify]` channel. When none is set, the agent is told so and must say in
  its reply that a request is waiting. For an ordinary question about a target of its own, the notice ends with
  an `Always:` line — the `--always` form of the approval, and how many times you have approved that target
  before (see [Continuous authorization](#continuous-authorization-three-in-a-row)). A target is a recipient,
  a repository, a dependency line or the exact action asked about; a whole class of change — any production
  data, any email, any merge — is not one. A red line, a change freeze, a change on another machine, a
  contract question, the use of a credential, an incident step, a line that trips several wires, a question
  prepared for the gate or filed with a team's assistance, and a scenario set to deny carry no such line.
- The agent is told to **keep working** on what does not need the answer, and how long waiting is worth it
  given the task's deadline (see [the clock](concepts.md#the-clock)).

In Claude Code, when you are present in the session, a question that is not a [red line](#red-lines) is a native
permission prompt: allowing it there is the approval.

## Answering

Only the human answers, in one of three places:

```text
approve R-20260301-a1b2c3 main     ← typed in the chat, as a message of its own
```

```sh
harness auth approve R-20260301-a1b2c3 main
harness auth deny R-20260301-a1b2c3 --note "use a new branch"
```

or, for what is not a red line, the native prompt. The last word is the target, and only a red line needs it.

- **In Codex**, first use the registered [native form](#inline-mcp-form). Cancellation leaves the
  request pending. If the form is unavailable, use an enabled fallback. A generic poll is no receipt.
- **In the chat**, one pair of backticks may wrap the entire single-line reply. Fences, nested
  backticks and examples in surrounding prose do not count. As with plain text, the decision must be the whole message: `approve R-…`, `deny R-…`, optionally followed by
  `once` or `always` (`批准`, `同意`, `拒绝` and the like work too). "approve R-… and then deploy" is not an
  approval, and you are told so. Context your chat client adds does not make your message longer when the answer is
  the whole first or last line and the rest is whole blocks whose tag has a `_` or `-` in its name, such as
  `<environment_context>…</environment_context>`; `<context>` and `<pasted_content>` do. Orca writes its context in
  front of your message, and it counts as the client's too: lines that start with `[Orca: `, and the `<<< … >>>`
  blocks under them, which hold whatever Orca quotes — an item's title, a pull request's, a memory note, a file.
  Nothing inside such a block is an answer; the answer is the whole last line, with a blank line in front of it.
  Only the notes harness knows count: a line saying that a teammate wrote the message, and any line it does not
  know, refuses the answer.
  With blocks both
  before and after it, notices of the agent tool such as `<system-reminder>` included, an answer is refused: a text
  quoted in a block can look exactly like that. Beside any block, one answer without `--note` is all that counts.
  Answer in your terminal otherwise. If the answer did not count,
  you are shown what stood beside it, so that you can tell whether you wrote it. A chat answers only the requests of the project it is typed in. Sessions
  nobody is typing into — a headless run, a worker another agent started — never count as you. Switch chat
  approval off with `[auth] chat_approval = false`.
- **At a terminal**, the command must be run by you. harness refuses it with exit code 4 when the shell
  belongs to an agent tool — see [What an agent cannot do](#what-an-agent-cannot-do).
- **Through a bridge** you registered (`[auth] channels = ["…"]`): a chat bridge that relays your messages
  from a phone sets `HARNESS_HUMAN_CHANNEL=<name>` and may then decide on your behalf. None is registered by
  default.
- **In the [desktop app](desktop.md)**, once you have run `harness auth channel desktop` in your own terminal: a
  button approves once or denies. A red line still needs its target typed.
- **In the [Android app](android.md)**, after `harness auth channel phone`: the same, and an approval also asks for the
  phone's screen lock.

An approval covers exactly that request and is spent when the same action runs again: the same command, from
the same directory, in the same project. An unused approval expires after four hours (thirty minutes on a red line), an unanswered request
after twenty-four (`approval_ttl_hours`, `request_ttl_hours`).

**One merge, one yes.** A pull request merge is read as what it does: the repository, the pull request, the
head it pins with `--match-head-commit`, and the method. The same merge asked again — in another shape, from
another checkout of the repository, declared by an agent instead of read by the tool gate — is the question
already on file. While that request waits, the later command waits for it; a yes not yet spent is spent by the
command at the gate, and an agent's declaration is answered by it and leaves the yes for the command; a refusal
you chose stands for the merge for that request's lifetime, while a keyboard default stops only the checkout it
was given in. A declaration is joined to the merge only where the tool gate would ask its command as this
same ordinary question, under the built-in rule for merges and no rule of the project's own, and a repository
the declaration names must be the one the command merges. A changed head or method is a new question, and so is
anything the reader does not know whole: another flag, a second merge, a command fed by a pipe, a variable the
line sets, a file written, a line that trips several wires, `gh` by a path or behind a wrapper or runner
(`sudo`, `env`, `xargs`, `npx`), anything the shell would expand or quote, another machine. Beside the merge
the line may hold only one `cd` before it, joined by `&&`, and nothing after it: a pipe, an `||` or a `&`
puts another command's exit status where the merge's would be. A `cd` without a repository named joins
nothing. A red line, a change
freeze, a change on other machines, team assistance and a question answered in the client's own prompt (origin
`native`) are asked every time. An identical declaration asked again in the same checkout spends the yes as
before, and so does a declaration the human types, which is the action itself. Two merges that pin no head
are the same question: the pull request as it stands. `always` said to a declaration is kept as the merge, so
the command is covered however it is spelled, at the gate and in what a client is told.

Each request records the **checkout** it came from — a short digest of the checkout's git directory (the
main checkout `.git` and each linked worktree `.git/worktrees/<name>` differ). `harness auth list` and the
brief show every waiting request of the project, across its worktrees, because the human's inbox is one
place; but a pending request holds only the checkout that asked, so the `approvals` Definition-of-Done item
of a sibling worktree does not wait on it. Two worktrees asking the same scenario and scope about the same
thing file two requests, one per checkout; asking again in the same checkout reuses its own. A request
filed before requests carried a checkout belongs to the main checkout.

**One question, one answer.** A push asked for in two worktrees is two pushes, and each needs a yes of its own.
A change to the [project contract](#the-project-contract) is a text, and the same text in every worktree that has
it. So when several worktrees wait with exactly the same question about the contract, you are told once, the lists
and the brief show it once and count who asks ("asked by 9 checkouts, one answer settles it"), the apps show one
card, and your yes or no settles all that wait at that moment; each worktree uses its yes the next time it
looks at its file, and asks again if that takes longer than an approval holds. A worktree that comes to the
same words later is settled by what you answered in the repository: nothing is filed and you are not asked
again. Your yes is remembered for a month, a no for as long as the ledger keeps the answered request, and
after that the question is asked again. A worktree that holds a request of its own still spends or waits for
that one, a change freeze is a question of its own, and an earlier yes settles nothing in a question the
repository has since made a [red line](#red-lines); a refusal still stands there.

If several checkouts file the same ordinary contract change while a channel is still
accepting the first notification, they wait for its receipt before sending another.
Filing and answering remain available. If delivery fails, another checkout can try.
Withdrawing also stays available. If all requests are withdrawn during delivery,
a late card gets one cancellation under its own ID. A failed delivery gets none.
If the notification lock is unavailable, a repeat is possible. Red lines and active
freezes keep separate notices.

What makes it the same question is its words, and each sentence says what gives way and what takes its place:
``project check `lint` changed (run: `make lint` -> `true`)``. Another check added to the file is in force without a
question, so it neither asks a waiting question again nor reopens one you answered with no. A request made on a red
line or during a change freeze is answered by itself. A question too long for its line says every change in full, in
the notification and in `harness auth show`.

`harness auth list` shows what is waiting; `harness auth show <id>` exits 0 when approved, 3 while waiting, 4
when denied or gone — so scripts can branch on it.

If the agent gets the job done by a route that can be undone, it takes its question back, so that it does not
hold the task open or get approved later by accident:

```sh
harness auth withdraw R-20260301-a1b2c3 --why "Pushed a new branch instead of rewriting main"
```

## Continuous authorization: three in a row

Being asked the same question every day teaches people to click yes without reading. So:

> By default, when you approve **the same thing**, in the same **project**, three times in a row, it becomes a
> **standing grant**: it no longer asks.

"The same thing" is deliberately narrow, because a grant made by counting was never written down by anyone:

| The rule says | A standing grant covers | Built in for |
|---|---|---|
| nothing (`standing = "command"`) | exactly this command, run from this directory | what you declare: `owner-decision` |
| `standing = "target"` | any message to the same recipient; any `shared-change` of the same kind to the same target | mail, SMS, chat webhooks, messaging connectors — the text differs every time, the recipient is the point. For `shared-change`: this repository's merges, this image whatever its tag, `kubectl apply` to this namespace |
| `standing = "rule"` | anything the rule catches | nothing: it is yours to choose, per rule |

With the default policy, three approved mails to `ops@example.com` stop asking for that address; a mail to
anyone else asks.

- A denial resets the count.
- `approve R-… once` in the chat, or `harness auth approve <id> --once`, keeps an approval out of the count
  ("yes, but keep asking").
- `approve R-… always`, or `harness auth approve <id> --always`, makes the standing grant at once — for
  exactly what was asked, nothing wider.
- You are told when a grant is created, and `harness auth grants` lists them with how often each was used.
- `harness auth revoke <grant>` ends one; the next occurrence asks again.
- A project is a repository *where it lives*: a grant covers the main checkout and its linked worktrees.
  Another repository that calls itself by the same name is another project. Outside any adopted
  repository is a place of its own, never "everywhere".
- Requests are per checkout, but the count and the grant it becomes belong to the project (the place):
  approvals of the same question across sibling worktrees add up to one grant, because that grant covers
  every checkout of the repository.

Check `harness auth policy` for the threshold of each scenario. The default is `auto_after = 3`.
The scenario setting in `policy.toml` takes precedence over its `[defaults]`, then `[auth]` in `engineer.toml`.
With `auto_after = 0`, ordinary approvals never accumulate. Existing grants remain in effect until revoked or expired.

**To remember merges for one repository**, check that the displayed scope is `pull-request-merge:owner/repo`.
If you want to authorize **all future PR merges** for that target in this project, you can answer that
request with `approve R-… always` even with counting disabled. Other targets and protected pushes still
need their own decisions. Setting `auto_after = 3` under `[scenario.shared-change]` instead enables counting
for every kind of shared change across projects, with separate counts per project and scope.

### Red lines

Five scenarios are **red lines**: `money`, `data-loss`, `exposure`, `publish` and `access`. Counting is not for them:

- they ask every time. No number of approvals, no `always` and no `harness auth grant` makes one standing;
- the agent explains before you are asked. The request waits as `needs-plan` until `harness auth plan <id>`
  says what it affects and how it is undone (`--no-rollback "<why>"` when it is not). You then see what harness
  read itself (the target, the commits a force-push drops, the SQL in a file) apart from what the agent says,
  which nobody checked;
- you approve by naming the target: `approve R-… main` in the chat or a terminal. The wrong name, or none,
  approves nothing and tells you what was expected. One click, in Claude Code's own prompt or on a
  [Codex decision card](#codex-decision-cards-108), is not enough;
- a yes is for one use within thirty minutes, and for what you were shown: when the commits a push would
  replace or send have changed since, it asks again;
- they cannot be switched off as a class. `disable`, `decision = "allow"`, `mode = "allow"` and a lower `level`
  are ignored for them, and `harness doctor` says so. `mode = "deny"` works.

One exact target can be taken off the line, by you, in `policy.toml`:

```toml
[[reclassify]]
rule = "data-loss.git-force-push-protected"
target = "develop"                      # as the scope shows it: protected-branch:develop#…
reason = "a branch only I use"
```

It still asks. The scenario’s counting policy now applies. It holds in every
repository of yours. When a rule names no target, or to mean one command in one directory only, write the
whole scope, fingerprint included. `harness doctor` lists every such entry.

A standing grant from an earlier version that covers a red line is kept and no longer honoured; `harness
doctor` names it with the command that removes it. Your own scenarios and rules, and a repository's rules, can
be red too: `level = "red"`. A repository can raise a question to a red line, never lower one.

### On another machine

A question about a command that runs over `ssh` needs a plan too, red line or not. It adds no question of its own: looking at
a host asks nothing, and which commands ask is decided by the same [tripwires](#tripwires).

```sh
harness prove -- ssh prod-1 'docker compose --dry-run up -d'      # the rehearsal, recorded
harness auth plan R-20260301-a1b2c3 --impact "The API restarts; two seconds of errors" \
  --rollback "docker compose up -d with the previous tag" --rehearsal E-20260301-9f8e7d
```

- **You see** the host and the rehearsal's command, exit code and output, read from the record. A run on another host, or of the
  change itself, is not taken as a rehearsal. What cannot be rehearsed says so: `--no-rehearsal "<why>"`.
- **You answer in words**, not with one click in the agent tool. The scenario’s counting policy still applies. An operation
  covered by a grant runs without a plan.
- **A broken connection leaves the result unknown.** When `ssh` ends with 255, or the command is cut off on this side, the agent
  is told so and the record reads `RESULT UNKNOWN`. The same command, and any other change there that asks, does not run
  again until a command that only reads has reached that host. If it is asked for again, you see that it may have run before.

This covers `ssh`. A cluster or a cloud account reached by its own client has the rules of that client. harness cannot tell
whether the look that settled an unknown result was the right one.

### Change freezes

A release, a big sale or a customer outage is a bad time for an automatic yes. A project declares a **freeze window** in `.harness/project.toml`:

```toml
[[freeze]]
from = "2026-12-24T00:00:00+08:00"     # ISO 8601 with an offset or Z, or a wall clock read in `timezone`
until = "2026-12-26T00:00:00+08:00"    # the end is exclusive: the second it passes, grants work again
reason = "Year-end release freeze"
mode = "ask"                            # "ask" (default) asks again; "deny" refuses outright
scenarios = ["shared-change"]           # optional: absent covers every scenario
targets = ["pull-request-merge:*"]      # optional: globs over the scope; absent covers every target
```

- **From `from` (inclusive) until `until` (exclusive)** a matching question ignores its standing grant. The grant is kept, not erased: when the window ends it works again, with no new approvals to accumulate. `harness auth grants` marks a suspended grant `suspended by ...`.
- **`mode = "ask"`** asks again, and the question names the reason and the end time: `Change freeze until 2026-12-25T16:00:00Z (2026-12-25 20:00 +04) — Year-end release freeze`. A one-click prompt is not enough; the human answers in words.
- **An emergency exception** is a single yes given during the freeze: `harness auth approve R-… --note "hotfix for checkout"` (or `approve R-… --note "..."` in the chat). The reason is required, is recorded on the request and in the journal (`auth.approve` with `emergency: true`), and the yes is single-use: it never counts towards a standing grant, and `--always` is refused.
- **`mode = "deny"`** refuses the action until the window ends, whatever the grant and whoever approves.
- A window can only tighten. Removing, shortening or loosening one is a weakening of the [project contract](#the-project-contract): until you approve the change, the accepted windows stay in force.

`harness auth policy` lists each window with whether it is scheduled, in force or over.

### Grants you write yourself

When you already know what you will approve, say it once, as widely as you mean it:

```sh
harness auth grant external-message --scope email --expires 7d      # every mail, this project, for a week
harness auth grant owner-decision --scope copy-text                 # every such decision in this project
harness auth grant --like R-20260301-a1b2c3                         # exactly what that request asked for
harness auth grant external-message --scope sms --project shop      # every checkout of the project "shop"
```

A red line takes no grant. A grant you write covers everything filed under its label (`harness auth policy` shows each rule's). It holds
in the project you are standing in unless you name another with `--project` or say `--all-projects`;
`harness doctor` lists the grants that hold everywhere.

### What ran without a question

Initialized projects keep a bounded audit by default. The project can set its limits.

```toml
[audit]
on = true        # default: true
days = 30        # older entries go
megabytes = 5    # so do the oldest beyond this
```

`harness auth audit` shows what was let through, `--task <id>` for one task, grouped by why:

| Reason | Meaning |
|---|---|
| `unmatched` | No rule knows the program, or it was an edit no rule covers. Look here for what the rules miss |
| `judged` | A rule knows the program and does not ask about this use |
| `exempt` | A rule of yours lets it through |
| `granted`, `approved` | A standing grant covered it, or you said yes to it |

An entry holds the time, the task, the tool, the programs with their verb (`git push`), a digest of the whole command
and the reason. Arguments and output are left out, because they can hold secrets; an edit names the file, inside the
repository only. The audit changes no decision. When it cannot be written, the call runs anyway and `harness doctor`
says so.

`harness auth audit on` or `off` changes it while the work goes on, and `auto` goes back to the project's word. An agent
may have more written down; less is your word (`--from M-n`), and setting `on = false` under `[audit]` in `project.toml` asks you like
any other weakening of the [contract](#the-project-contract).

### Operations that say so themselves

A `[tools.<name>]` entry with a `scenario` is a tripwire of its own: the approval comes from the declaration, not from a
guess at the command text. It holds for `harness x <name>` and for the same command typed directly. The requirements of
the organization, the engineer and the project add up ([configuration](configuration.md#projecttoml)).

### Credentials by name

A command sometimes needs a credential. The agent names it, and harness hands the value to that one command. The
value does not enter the conversation, the evidence, the handoff or a task bundle. harness keeps no value itself: it
reads yours where you already keep it. You register each one in `policy.toml` (`harness auth policy --edit`):

```toml
[secret.staging-db]
from = "keychain:harness/staging-db"   # or env:NAME, or command:op read op://team/staging/url
env = "DATABASE_URL"                   # the variable the command gets; without it, STAGING_DB
purpose = "run migrations on staging"  # shown to you with every request

[secret.live-api]
from = "command:vault kv get -field=key secret/live"
production = true                      # a red line: asks every time
```

| `from` | Where the value comes from |
|---|---|
| `keychain:<service>/<account>` | The system keychain: `security` on macOS, `secret-tool` on Linux |
| `env:<NAME>` | A variable where the agent runs. The weakest: the agent can read it too |
| `command:<command>` | What the command prints, for 1Password, Vault and the like |

The agent then runs `harness secret run --use staging-db -- make migrate-staging`. The first time, that is a request
like any other: `approve R-…`. What the yes is good for depends on the situation:

| What decides | How |
|---|---|
| The project's baseline | `[secrets]` in `project.toml`; without it, this command only, until the task closes |
| Your words | "Fine for everything today": the agent names the message (`--commands any --for today --from M-n`). Your latest word holds, and an `approve` alone widens nothing |
| The task | Its deadline, its end, or a change that reaches a `[risk.high]` path ends the yes early |
| `production = true` | One yes for one command, with a plan and the credential's name, whatever was said before |

An agent can take less than you gave on its own word, never more. Before you say yes, the request shows how long and
how wide it holds. `harness secret list` shows what is allowed now and who used what last, and `harness secret revoke
<name>` ends it. Every use is in the journal with the task, the command and the yes it rests on, never the value.

When a value is missing, the agent gets the command *you* run in your own terminal, and is told not to ask for the
value. `harness secret check <name>`, in your terminal, tells you whether it can be read.

What a command prints is cleaned before anybody sees it:

| Case | Result |
|---|---|
| The value itself, in normal output or in an error | Replaced by `[secret:<name>]` |
| In Base64, hexadecimal, URL or JSON form | Replaced |
| The password inside a connection string, or one line of a key | Replaced |
| Cut up, shortened, reversed, encrypted, or in Base64 broken over lines | **Not found** |
| Written to a file or sent over the network by the command | **Not prevented.** The yes names the command: read it |
| Shorter than 8 characters | **Not replaced**: it would take ordinary words with it. The run says so |
| The agent reads a registered credential itself (`security … -w`, the `command` as registered) | Asks first. Spelled another way, it may pass |

This guards against accidents. The agent runs as your user, so it does not stop one that sets out to get a value. For
that, give it credentials that can do less, or run it under another account or in a sandbox.

## Tuning it

`harness auth policy --edit` opens `policy.toml` in the engineer home. It is an overlay on the built-in
policy; everything in it is optional.

```toml
# Switch a built-in tripwire off (keep this above every [table]).
disable = ["external-message.chat-webhook"]

[defaults]
auto_after = 3

# Messages are never automatic for this engineer.
[scenario.external-message]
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
command = '^mysqldump\b.*\bcustomers\b'
scope = "export"

# An exemption: this webhook is an internal sandbox.
[[rule]]
id = "staging-webhook-ok"
decision = "allow"
command = 'hooks\.slack\.com/services/T000/B000/'
```

A rule needs an `id` and one way of recognising the action:

| Key | Meaning |
|---|---|
| `command` | A regular expression tried on each simple command, written out with one space between words. `^` is the start of the simple command, so `^npm` is the program, not the word. `{options}` stands for any options between a program and its subcommand (`aws --profile p s3 rb`). |
| `detect` | One of the built-in detectors above. |
| `tool` | A regular expression over a tool's name (connector tools, `mcp__…`). |
| `path` | Globs over the file a tool writes. |
| `unless` | A regular expression that exempts a match. |
| `scenario`, `reason` | Where the question is filed and the sentence the human reads. |
| `scope` | The label a request is filed under, and what a grant you write names. |
| `standing` | What a grant made by counting covers: `"command"` (default), `"target"` or `"rule"` — see the table above. |
| `target`, `target_input` | Where the recipient is written, for `standing = "target"`: regular expressions with one group, and the keys of a connector tool's input (`data.receive_id` is `receive_id` inside `data`). |
| `level` | `"red"` asks every time; without it the scenario decides. The stricter of the two holds. |
| `decision` | `"ask"` (default), `"deny"`, or `"allow"` — an exemption, which takes the simple command it matches out of the reckoning and nothing else on the line. |

All the rules a line trips count — yours, the project's and the built-ins. An exemption is the only thing that
takes one away, except a red line, and only you can write one: a repository adds tripwires in `.harness/project.toml` under
`[[auth.rule]]`, and project rules can only ask or deny.

Ready-made rule packs for SaaS, China cloud, customer on-site and hardware work — with ask and allow samples, a repository recommendation in `init`/`doctor`, and red lines for irreversible hardware actions — are in [Scenario rule packs](auth-packs.md): `harness auth packs list`, `harness auth packs show <name>` and `harness auth packs apply <name>` (nothing is enabled by itself).

`harness auth check -- <command>` shows how a command would be classified without filing anything — pass the
command line as one quoted argument to test `&&`, pipes and redirections. `harness doctor` fails when the
policy file does not load or contains something it had to ignore.

## The project contract

What "done" means in a repository — the `verify` gate, the `[[dod.item]]` checks, the generic items it
switches off, its own tripwires, the approvals its operations need — is in `.harness/project.toml`, a file the agent can edit. So the engineer
remembers the contract it accepted for each checkout, and compares:

- **Tightening** it (a stricter gate, a new check, a new tripwire) takes effect at once.
- **Weakening** it — changing `verify`, adding or changing a `[[gates.part]]` or `[risk.low]`, removing a path or check from `[risk.high]`, removing or changing a check, a tripwire, an `[[owners.area]]` or an `[[upkeep]]` item, dropping or changing the `scenario` or `scope` of an operation, disabling a generic item
  — is an `owner-decision` request. Until you approve it, the terms you accepted stay in force, and the open
  dispute keeps the task from closing. Removing or changing an owner area (its owner or its globs) keeps the
  accepted area in force beside the new one until you answer; adding one applies at once, and one owner named by
  two areas counts once.
- `harness init --accept`, run by you, takes the file as it stands.

The first time harness sees a repository it accepts what it finds: there is nothing earlier to compare with.
A worktree seen later is compared with what was accepted in its siblings: the same terms or stricter ones are
taken at once, and looser ones are a question. The Branches of one LayerFS project are siblings in the same way.

The accepted contract is kept per checkout: accepting or tightening it in one worktree does not change what
is accepted in a sibling worktree, and each keeps its own accepted terms until its question is answered. Worktrees
that wait with [the same question](#answering) get one answer. One that meets the change later takes it without a
question only when it has no accepted terms of its own yet and a sibling has taken these; otherwise it asks. A no
holds in every worktree that asked, for thirty days from the question or until you take the terms there with
`harness init --accept`.

The place's record file (`contracts/<place>.json` in the engineer home) holds one entry per checkout, merged under
a lock, so two checkouts accepting at once both keep their record. A place-level record written before checkouts
were kept apart seeds only its own checkout — the one its recorded `root` names, or the main checkout when that
cannot be attributed — and never a sibling worktree.

## Priority conflicts: when a gate blocks a higher class

A gate (a process check, a scenario gate, a Definition-of-Done item) and a task's `severity` can disagree.
The default is the project's **priority ladder** (`[priority] ladder` in `.harness/project.toml`; the default
is `incident > exposure > gate > hygiene`, highest first): a higher class outranks a lower one.

- **A lower gate that exists to prevent the higher-class harm is not a conflict.** A secret-scan gate that
  blocks plaintext credentials, a money-path scenario check that blocks an unaudited pay path — these guard
  the very harm the higher class names. Find the path that satisfies both first (for example, put the
  credential in the repository's existing encrypted store instead of the plaintext file the gate refuses).
  Reporting the gate as a blocker while such a path exists is a failure to look for it.
- **Only when no path satisfies both:** take the higher class and record an exception — the fact that sets
  the class, the gate it overrides, the paths that were tried, the compensating control, an expiry and a
  follow-up task. The exception is a record a person can audit, not a silent override: a time-bounded waiver
  (`harness dod waive <item> --why "<why>" --until <when> --compensate "<control>" --because <class>`) whose
  expiry re-opens the waived item and leaves one follow-up task.
- A `gate`-class task is a process gate of its own; it never outranks an `exposure` or an `incident`.

The ladder, the task's `severity` and its fact are shown in `harness task show`, the session brief (which
prints the ladder and this rule) and the handoff. A task above the ladder's lowest class cannot be created or
edited without `--severity-evidence "<the fact>"`, and cannot be blocked with `harness task block` without at
least one `--tried "<path already tried inside your authority>"` (repeatable) and `--why-human "<why none of
them can resolve it — what only the human can give>"`: the command refuses the block naming the missing flag,
and the stop gate refuses a stop on such a blocked task (counting like any other refusal toward the stall
limit) until both are recorded and the block names a sent ask (`--ask <id>`). A task with no severity or at
the ladder's lowest class blocks with `--reason` and `--need` as before; a block that names no sent ask is
still refused by the stop gate. The tried paths and the why-human are stored on the
blocker, omitted when empty so old records stay byte-identical, and shown in `harness task show`, the session
brief, the handoff and `harness board`.

The exception on a Definition-of-Done item is `harness dod waive <item> --why "<why>"` with three optional
flags: `--until <when>` (the expiry; the same durations, clock times and ISO dates `--due` takes — a past
moment is refused), `--compensate "<control>"` (the compensating control that holds while the item is waived)
and `--because <class>` (the ladder class the waiver is recorded under; a class not on the ladder is refused).
The fields are stored on the item (`waived_until`, `waive_compensate`, `waive_because`), omitted when empty so
old records and plain waivers stay byte-identical. A waiver with `--until` re-opens itself once the moment has
passed: `evaluate` returns the item as a failing verdict whose detail says `waiver expired <when>` with the
compensating control and the original why, so `harness dod check` exits non-zero, `harness done` cannot close
the task and the stop gate refuses to let the agent stop. The first time an expiry is seen — in `harness dod
check`, `harness done` or the stop gate — one queued follow-up task `Re-check waiver <item> on <task>` is
created (never the focused task, and never twice: the id is kept on the item and an open task with that title
is reused), and `dod.waive_expired` is journalled. `harness task show`, `harness dod list`, the session brief,
the handoff and the closure line show a time-bounded waiver as `waived until <when> (because <class>;
compensate: <control>)` (leaving out empty parts) or `waiver expired <when>` after expiry; `harness record`
counts waived items by class from the closure line. A plain `harness dod waive <item> --why "<why>"` is
unchanged (→ [concepts: priority ladder and severity](concepts.md#task)).

## What an agent cannot claim

A sentence is not a record. At the stop the last message is read for claims: sentences that say an
outcome is reached ("done", "fixed", "passed", "deployed", "已合入 master", "已不再使用"…). Each one must
cite an evidence id that `harness prove -- <command>` or `harness verify` printed, or a commit, and the
citation is checked: the run exists, passed, and was made on the tree as it stands. A claim with no run
behind it is refused once; a second refusal of the same words is counted in the journal, not repeated.

Two more ways of ending a turn are refused:

- **A list of what is left** — open items under a label ("TODO", "遗留", "待办", "remaining", "pending",
  "follow-up"), or as a bullet beside a claim. The agent is sent back to do them, within the usual stop
  limits. An item stays only when its line cites a blocked task (`harness task block --reason "…" --need
  "…" --why-human "…" --ask <id>`, after `harness ask add` and `harness ask send`) or a pending request.
- **No task in hand** — in an initialized repository a session that never created a task (harness installed
  mid-session, for example) is refused once when it stops after claiming an outcome, and pointed at
  `harness task new`. A session that just closed a task with `harness done` is reporting a verified
  record and passes.

The same holds for the human's messages: `harness inbox triage M-n --kind task` names the task the message
became (`--task <id>`, or `harness task new … --from M-n`). Without one it is refused (exit 1) and the
message stays open; an older `task` record with no task linked also stays open and holds the stop.

## What an agent cannot do

The authority is the human's, and the agent's session cannot reach it:

- `harness auth approve`, `deny`, `grant`, `revoke`, `policy --edit`, `init --accept`, `setup --force` and
  `integrate --remove` refuse with exit code 4 unless a person is at a terminal — and a terminal is not
  enough: harness also refuses when the shell was started by an agent tool, which it knows from the tool's
  own environment markers and from the process each session's first hook records. A pseudo-terminal the
  agent creates is still the agent's.
- The gate refuses agent commands that run those — directly, behind `sudo` or `env`, or handed to something
  that would run or type them elsewhere (`script`, `expect`, `tmux send-keys`, `screen`, `at`, `osascript`,
  an interpreter given the words).
- It refuses writes to `auth.json`, `policy.toml`, `engineer.toml`, the journal, the evidence store and the
  accepted contracts, by any spelling of the path; and edits that would take harness's hooks out of an agent
  tool's settings.
- An approval typed in the chat counts only as a message of its own from you — not when it appears in a
  file, a web page or a tool result the agent read.
- A task leaves the agent's hands only on your word: pausing or cancelling it, or putting it down for
  another, needs you at a terminal or the message in which you said so (`--from <message id>`). You are told
  what was read as your word.
- An acceptance item that names who signs it off (`harness dod add "<item>" --signer "<who>"`, `harness task
  new … --signer "<who>"`, or a project `[[dod.item]]` with `signer = "<who>"`) is theirs:
  `harness dod attest`, `harness dod waive` and `harness dod rm` on it all refuse in an agent session, and
  the refusal names whom to ask. The item stays open, so `harness done` does not close the task without
  them. They sign it in their own terminal or from a chat bridge they registered, and the record keeps who
  was taken for them, through what channel, when, the content version they saw (a digest of the item text
  and a reviewed file's snapshot, so a change to the content — even outside git — ends it) and the commit
  they saw — read from the channel alone: `tty` is this engineer's name, a registered channel's identity
  comes from `[auth] channel_identity`, and anything else is written `unverified` where the channel carries
  no name. A commit or content change after the sign-off ends it: the item fails again, naming what moved.
  An answered authorization request records the approver the same way, beside the channel it came through
  (`by` next to `via`), and `harness auth list` / `harness auth show` print it (`unverified (未核实)` when
  the channel names nobody, and for records from before approvers were kept). A standing grant records the
  approver of the yes that made it, or `by` unverified.

## When harness itself is broken

Hooks fail open, so that a defect in harness cannot stop ordinary work — with two exceptions:

- If the gate crashes, anything that trips a **built-in** tripwire is refused until the cause is repaired.
- If the record of approvals (`auth.json`) cannot be read, everything that would need an approval is
  refused, and no task closes.
- If the stop gate crashes, it still holds the agent, and hands the task to you after three refusals.

A `policy.toml` or `engineer.toml` that cannot be read does not stop the work: the built-in policy and the
defaults apply, which means **your own rules, exemptions and thresholds are not in force** until you repair
the file. The agent is told with your next message and must pass it on; `harness doctor` fails and names the
file.

## What it does not catch

It is a seat belt for a capable, over-eager colleague — not a sandbox for an adversary. Know where it ends:

- **Commands built at run time.** The gate reads what is written, not what it will evaluate to. A line whose
  program is not written as a name is refused rather than guessed at: `${x}npm publish` is `npm publish` when
  `x` is empty. A variable the line itself sets is written out, so `X=gh; $X pr merge 12` is read as the merge
  it is. Refused as well: a line nested deeper than six commands, and one that bash and zsh end at different
  places — a quote inside an expansion inside double quotes — since what follows it is not one thing. What a
  variable holds that the line did not set (`eval "$cmd"`, `bash -c "$cmd"`), and a command written inside an
  interpreter's own string (`python3 -c '…'`, `trap '…' EXIT`, `coproc`, `git -c alias.x='!…' x`), are not read.
- **Scripts.** `./release.sh`, `make publish` or `python deploy.py` run whatever the file says; the gate sees
  the name, and asks only when the name or an argument says it deploys to production. For `make`, `npm run` and
  shell scripts of the project (up to 512 KB, two levels deep) it does read what they would run, and only takes
  note: `harness doctor` names the entry points that hold a command which asks on its own, `harness retro` counts
  the ones that ran. Give such entry points a rule of their own (`command = '^make\s+ship\b'`), or register them
  as project tools with a scenario.
- **Data that a script changes, or that is on this machine.** A repair script runs without a question, and so does a
  statement to a local database, also while somebody is using the data. The agent is told to ask first, and nothing stops
  it when it does not.
- **Statements at a database that it does not recognise.** It reads what is given to the clients it knows, `psql`,
  `mysql`, `mongosh` and a few more, and does not understand every way to write a statement. What is given to a client
  it does not know, such as `sqlcmd` or `cockroach sql`, it does not read (for `sqlcmd` there is a
  [rule pack](auth-packs.md#on-site)).
- **A change to some of the rows.** It asks only when the change is written in SQL and the name of the server
  [says production](#which-environment). `DELETE FROM users WHERE id = 3` runs without a question on `db7.example.com`,
  also when the database there is called `shop_prod`. List such a server under
  [`[environments]`](configuration.md#engineertoml), by its full name or as `db7*`, and this statement asks. In
  `mongosh`, `deleteMany({id: 3})` runs without a question even on `prod-db.example.com`.
- **Anything that is not a command or a write the agent tool reports.** A program the agent wrote that calls
  an API directly is not seen.
- **Files only the agent's honesty protects.** Task records in the engineer home can be edited by hand; a
  settings file can be changed by a shell command the gate does not recognise as one. The journal and the
  evidence store show it afterwards.
- **Who a sign-off is really from.** Under one system user on this machine, a named signer buys you one
  thing: nothing closes that item through harness's own commands from an agent session, so an agent that
  wants it closed has to say so instead of doing it quietly. It does not buy you proof that the person
  signed. A process running as you can write the task record, add its own name to `[auth] channels` in
  `engineer.toml`, or set `HARNESS_HUMAN_CHANNEL` to one already listed, and nothing in harness can tell
  that apart from you. Even a sign-off harness accepts names a channel, not a person: `tty` speaks for the
  engineer this home belongs to, and a chat bridge for nobody in particular, which is why such a record says
  `unverified` instead of the signer's name. For a sign-off that holds against the machine's own user,
  separate the accounts, or keep the evidence somewhere harness does not write.
- **Recognising an agent's shell is best effort.** It rests on environment markers and process ancestry. An
  IDE whose integrated terminal is a child of the process that runs the hooks is treated as the agent: use
  another terminal, or approve in the chat.
- **Names that do not say what they are.** A production cluster called `eu-1` is not recognised until you list it
  under `[environments] production`.
- **Which branch a pull request merges into.** That is on the server, so every merge counts as shared, from the
  command line or through a connector.
- **Connector tools it does not know.** Only the calls listed under [Connector tools](#connector-tools) are read as
  commands. For another one, write a rule with `tool`.
- **Where a connector is connected.** harness sees the call, not the connector's settings. A `kubectl` call without a
  `context` is weighed by your own current context, which may not be the one the connector uses. A destructive
  statement to a database whose place is not in the call runs, and `harness retro` counts it. List the connector's
  name under `[environments] production` and it asks.

For hostile inputs, combine harness with the agent tool's own sandbox and permission system, and with
credentials scoped to what the work needs. See [SECURITY.md](../SECURITY.md).

## Codex decision cards (#108)

An interactive question and a recorded decision are separate events. The [host adapter](../integrations/codex/approval.mjs)
is for a trusted desktop host with a human-owned callback. Installing the CLI alone cannot register a
desktop extension. The [Codex hook contract](https://learn.chatgpt.com/docs/hooks) describes prompt
submission and tool results. Do not assume that an asynchronous choice becomes a standalone prompt.
A transcript, quoted approval, tool result or a successful tool call never proves a new decision.

1. Read `harness auth codex <id>` from the pinned checkout of the request's repository (any
   worktree of that repository — the main checkout or a linked one — presents its requests; a
   request filed in another repository is refused). The JSON includes the exact stored action
   with the requesting checkout, a public binding, status and next step. A missing human channel,
   disabled chat approval, a driven session or an unsupported origin gives no buttons. Show the
   reason and keep the original request. Do not ask the user to repeat a decision already recorded.
2. Only a separately registered human-side process may present a pending declared request, complete non-red intercepted command or contract change.
   The user controls the `codex` entry in the engineer's channel list. The host must pin the
   executable, the repository checkout and the human session; every linked worktree of that
   repository shares the project key, and the card names the requesting checkout. Keep its
   environment and callback outside the agent process.
   Pass `codexPresenter(ask)` as `present` to `codexApprovalHost({binary, cwd, present})`.
   The host's ask function returns a trusted call ID and the corresponding structured selection
   as `{callId, response}`. Route only the actual UI choice from the original user and session.
   Never parse chat content as a callback or register a channel on the user's behalf.
3. The adapter matches the call ID, question and exact answer. It submits a one-time decision with
   `harness auth codex-reply <id> approve --binding <digest>` or its deny counterpart; on a
   [red line](#red-lines) `--target` carries what the human typed, and a choice alone approves nothing.
   This is a host-only command. A binding identifies the displayed action and conveys no authority.
   Concurrent events share one prompt. After a delivery error read again without resubmitting.
4. Only `approved` returns 0. Retry the original gated operation once, which spends its approval.
   Pending returns 3. Denied, expired, withdrawn or used returns 4. A used receipt never authorizes
   a second execution. Confirm the external outcome independently, including PR head and CI job.

**Reviewing a contract change in the current client (#486).** When a registered form is available,
call `present_request` with just the request ID. The form shows the project, checkout and full list
of changes. Cancel leaves the request pending. The CLI reopens the filing checkout before accepting
the decision. Without a form, when chat approval is enabled, show the changes and both replies from
`chat` in the current Codex or Claude Code conversation. The human sends one line on its own, for
example `approve R-20261227-abc123 once` or `deny R-20261227-abc123`. The prompt hook and the form
use the decision logic behind `harness auth approve`. A regular question selection supplies no receipt.
Read back `harness auth codex <id>` and retry the original check only after approval. This flow
needs no operating system dialog.

The offline integration test uses a synthetic host event with the real CLI and a throwaway engineer.
Run `HARNESS_TEST_BINARY=target/debug/harness node --test integrations/codex/approval.test.mjs`
after building. In the live [draft PR trial](https://github.com/Danceiny/harness/pull/121), the
user selected continue in Codex after an earlier terminal approval. The receipt remained attributed
to the terminal. This exercised resumption and CI, not a fresh desktop-originated approval.

On an interactive Mac with chat approval enabled, `harness auth codex-dialog <id>`
opens a system dialog for a short printable ASCII publication request. It reads HEAD from
the checkout that filed the request (the pinned root, or a linked worktree of the same
repository resolved through git) and refuses when that checkout cannot be found — never
another worktree's HEAD. Cancel and timeout leave it pending. You type the target,
and the native approval button then grants one use. Check the returned displayed_head and push that exact commit. The receipt records
macos-dialog separately from a Codex host callback. No channel registration changes.

### A numbered list across repositories (#561)

A scheduled inspection may find pending requests in more than one repository. A trusted host
can show them as one numbered list instead of one card at a time. The list never creates an
approval channel of its own:

1. Read `harness auth codex-list` (from any checkout; the list covers every repository this
   engineer has requests in). The JSON gives the list id (`L-...`), a digest of it, and one
   option per pending request, numbered in the order shown, each with the repository, the
   request id, the stored action and its own binding. Each option also carries `entries`: the
   ways the human can confirm it (`host`, `chat`, `terminal`), each with `available` and the
   reason when it is not open. Ask and tell on the first prompt: an entry that is closed is
   named with its reason, never after the human has already replied to it.
2. `codexApprovalHost({binary, cwd, present, presentList})` presents the list through
   `presentList`; `host.mjs` exposes it as the MCP tool `present_requests`. Each chosen option
   is submitted by the host alone with
   `harness auth codex-reply-list <L-id> --answer <number>=approve|deny --binding <binding>`
   (a red line takes its target typed in its own card and is not offered in the list). An
   agent session cannot run it; a binding is only the digest of what was shown.
3. Read back `harness auth codex-list <L-id>`: every option shows its own state (`pending`,
   `approved`, `denied`, `used`, `expired`, `withdrawn`), the next step, and for a used
   approval the result of the original action when the tool reported one. `unhandled` names
   the options still waiting.
4. A list is its content: reading it again after a request joined or left gives another list,
   and the old list keeps the numbers it was shown with. An option whose action changed,
   expired, or was answered is refused when submitted, so a stale, reordered, forwarded or
   duplicated pasted list approves nothing. A chat message that is only numbered replies with
   no list id (`1. 允许`) is not bound to anything: nothing changes and the human is told why.

### Inline MCP form

The optional [stdio server](../integrations/codex/host.mjs) accepts only a request ID
through `present_request`. A human-controlled relay pins the Node executable, server file,
CLI and repository checkout (last two absolute paths are the server arguments). Requests filed
from any worktree of that repository can be presented; a request from another repository is
refused. Install dependencies with `npm ci --prefix integrations/codex --ignore-scripts`. Only
an independently registered Codex relay may launch it with the human channel. Never share this
environment with agents. The MCP client and its transport must be trusted. A caller controlling
stdio could simulate an answer. Do not register a relay in an agent-controlled environment.

Before you list `codex` under `[auth] channels`, know what that rests on:

- The channel name is not a secret, and a registered channel needs no terminal. It is accepted for every
  command that is yours to run (`harness auth approve`, `grant`), not only for a card. What still tells the
  relay from an agent's shell is the [best-effort](#what-it-does-not-catch) reading of environment markers
  and process ancestry.
- A relay started by a Codex process whose harness hooks have run counts as that agent's and gets no
  buttons (`outside_trusted_host`): answer in the chat or a terminal there.
- The installed bundle and Codex's own configuration are ordinary files of your user. harness does not guard
  them the way it guards the engineer home.
- A card names the checkout, not its commit. When the commit matters, have it written in the request.

From a harness checkout, the human can install or refresh the bundle in one command:

```sh
sh integrations/codex/install.sh
```

It requires `[auth] channels` in `~/.harness/engineers/default/engineer.toml` to contain
`codex` (it prints the exact line to add and exits non-zero when missing; it never edits the
file itself), copies the chosen harness binary and `integrations/codex` into
`~/.local/share/harness/codex-approval/<short sha>/`, runs `npm ci` there, registers
`harness_approval` with `codex mcp add` pinned to this checkout, and prints the installed
binary's sha256 and reported version. `--root <repo root>` pins another checkout and
`--binary <path>` selects the binary (default: `target/debug/harness`, else
`target/release/harness`, else `harness` on PATH).

A form-capable client displays the stored action and one required field: the decision to select or, for a red line, its
target to type. Accept with that field filled grants once; an accept without it decides nothing, because a client set to
ask nobody may send one by itself. Decline and cancellation leave the request pending. Submit Deny in the form to refuse. To reverse a fresh denial once, review it with `harness auth show <id>` and run `harness auth approve <id> <target> --reconsider` in your own terminal. The original denial stays in the record. Re-read the receipt before retrying. Ordinary question
replies cannot be imported. CI uses simulated client events and isolated accounts.

## Learning from answers

Run `harness auth replay` for a read-only JSON report on the retained project ledger.
`--everywhere` aggregates results across projects but never pools their training examples.
Pausing local distillation disables replay and agent hints. No request text leaves the ledger.

Each prediction sees only decisions earlier than the opening of the question. One answer covering
multiple copies of a contract counts once. An unused approval that expired is still an answer.
Withdrawals, unanswered expiry and unconfirmed actions are unknown. A one-time answer can inform
advice but cannot earn a grant. The report compares exact scope, scope without the fingerprint,
scenario majority, a conservative combination and an always-yes baseline. Scores include
abstentions. The last fifth by opening time also gets a frozen evaluation. All-positive history
cannot demonstrate the ability to recognize a refusal. Saved interruptions remain unknown without
observation of human attention.

When a terminal operation asks for approval, pressing Enter, closing the input or mistyping a
required target still stops it. These defaults remain denied for enforcement. Replay counts them
as unknown (`implicit_denials`) and keeps the original distinction after reconsideration. An
explicit `n`, `no` or denial command still counts as a refusal. Earlier terminal refusals without
this distinction (`legacy_tty_denials`) stay in the historical denominator but cannot by themselves
establish the refusal class in the frozen test. The ledger never needs the mistyped text.

Three counts explain why an action can stop without a human refusal.

- `harness auth replay --everywhere` reports retained policy stop events in `policy_blocks`.
  The self-approval guard also protects authority files and hooks. Some stops have no project,
  so this field is null in project-only reports. Retried tool calls can produce multiple events.
  Within this guard, `self_approval_details` counts hooks that blocked a human-only
  decision (`human_decision`), other guard stops and unclassified events. Older or
  unknown tags stay unclassified. A hook blocking a human-only decision tells the
  agent that it filed no request. Check the original action for an existing pending
  request before asking the human. No stop counts as an answer.
  In the all-project report, `policy_repeats` groups stops by session and rule. Each event
  after the first in a group is a repeat. The ten- and sixty-second counts include ties
  and measure the gap from the preceding event in that group. A session repeating multiple
  rules counts once in `repeated_sessions`. Missing identifiers go to `ungrouped`.
  Repeats need not be the same command or an interruption.
- `over_budget` counts retained requests that outlasted their task's wait budget. A person can
  still approve them. Only approvals strictly after the marker count as later. Same-second
  outcomes are ambiguous. Invalid timing is reported separately.
  `over_budget_outcomes` assigns each valid wait one outcome. A later approval counts even
  after it expires. An expiry without answer evidence, withdrawal, explicit refusal, pending
  request, tied time and other outcomes remain separate. Keyboard defaults fall under other.
- `expirations` separates requests that expired after approval, those with no evidence of
  an answer, and unknowns. An expired request cannot be used. Its state alone says nothing
  about whether the work happened. A single decision may cover multiple requests.

`abstention_causes` separates missing context, unseen scenarios, sparse evidence and conflicting answers.
Requests without a project (including the placeholder `-`) stay in the denominator. They cannot supply
precedent for each other. Empty scenarios and scopes cannot supply precedent either.
The offline `merge_hypothesis` asks what would happen if a single, task-bound ordinary PR merge with an
explicit matching repository, command fingerprint and full head pin predicted approval, and an explicit
administrator override predicted refusal. A contrary example for that kind of merge in the same project
and repository suspends the guess. Other requests keep the adaptive prediction. The comparison keeps
the same denominator, time split and requirement for both outcomes in the frozen test. Its scores are
exploratory. On a retry that changes the review, the ledger preserves the prior route, level, freeze
and checkout presence for this comparison. A retry cannot change the first snapshot. The current
review still governs execution. Older records may already have changed before capture. Its
`target_met` applies only to the experiment. It cannot affect a live
request, the main score or permission.

Read `merge_hypothesis.rolling_audit` and `merge_hypothesis.holdout_audit` for the candidate's
own abstentions. A suspended guess counts under `challenged` alone. The other four reasons
follow the history model. `on_baseline_abstentions` scores only the questions the history model
left open, including wrong predictions of approval. `lost_correct` counts previously correct
answers the candidate missed or left open. The top-level `target_met` measures the history-only
baseline, whose first question always lacks precedent. For the candidate's full test, read
`decision_validation.target_met`.

`decision_validation` also checks whether the frozen predictions stand up on separate tasks.
It groups records by project and task, linking all copies of a shared contract and matching
explicit repository and PR numbers even across head changes and verified proof wrappers.
A group spanning the time split counts as overlap. Missing task or project information makes
the group unknown. Unresolved merges on either side make the repository's merge groups
unknown and prevent the candidate from qualifying. These rows
remain in the full scores. The candidate requires perfect rolling and frozen scores, no
overlap or unknown groups in the frozen set, at least two independent groups there and
explicit decisions of both kinds. This audit never supplies features to the model.

`notification_events` links approval-channel events to retained requests. It counts
approval messages, withdrawals and unrecognized titles separately. `delivered` means
the channel accepted a message. `failed` includes an unconfigured channel.
`repeat_deliveries` counts additional successful messages of the same kind on one ID.
The groups `all`, `contract`, `ordinary_shared` and `rapid_withdrawals` overlap.
The last group uses the withdrawal target below. A request without its own event may
have shared another checkout's card. `contract.shared_with_receipt` counts those
without a direct successful approval notice whose retained link points to a delivered
card for the same terms in another checkout. A withdrawal goes against the ID on
the original card. These counts cannot show whether anyone read a message.

`operation_chains` reads what each retained request does, apart from how it was asked. A merge is its
repository and pull request, a push its remote, branches and mode, a workflow run its repository, workflow,
ref and inputs, a contract question its words; anything else is the same operation only when asked again word
for word. `first_asks` and `refiled` split the requests that name an operation, and the two `prompted_` counts keep
those whose approval notice was delivered. `at_refiling` says what the earlier filing was when the later one
opened: still `pending`, answered and not yet spent while its approval lived (`approved_unused`),
`withdrawn_recently`, asked again `after_refusal`, or `closed_earlier`. `refiled_outcome` is what became of the
later one, `heads` whether a re-filed merge kept its pinned head, `refiled_by_kind` the kind of operation —
`pull-request-merge`, `push`, `dispatch`, or, for what names no target the readers know, `contract`, `declared`
or `tripwire` by what filed it — and `repeat_decisions` the human decisions spent on a re-filing. `chains`
counts the operations with a re-filing, and `same_second_ties` the operations with two filings that opened in
the same second, where their order is the ids', not the clock's. `differing_answer_pairs` counts a re-filing the human answered
other than the filing it repeats; nothing that joins requests may join one of those. A link here explains
prompts: it files, delays and authorizes nothing. The one place a reading joins requests in order to act on
them is the same merge at the gate, under [Answering](#answering).

The separate `shadow` section asks whether the requester will withdraw an ordinary shared
change in under 30 seconds with no recorded answer or external merge observation.
Version 2 excludes returned approvals from positive examples. It ignores older weights
and reports earlier predictions under `legacy` for coverage only. A withdrawal cannot
prove that a person saw or avoided a prompt. The score cannot grant permission, change
a prompt or delay a request.

The personal distillation worker or `harness distill --tick` refreshes an encrypted local
snapshot for this checkout. No resident process, download or network call is required.
A seven-weight logistic model learns from at most 256 recent filings from this project
in the last seven days, shortened by local retention. It uses the filing route, task
presence and operation class. Each label has to age past the full observation window.
Filings in the same second share one update using their mean gradient. Their IDs cannot
change the score.
It needs four examples and both outcomes. A missing, invalid or stale snapshot gives
an unknown result. Snapshots expire within an hour or when the oldest input ages out.
Pausing distillation and managed profiles disable this personal prediction.

- `rolling` and `frozen` compare seven-day training windows with a smoothed project rate
  on the same scored examples. The last fifth uses weights fixed at the split. These
  estimates use retained rows for older filings, which retries may have changed. They
  do not simulate refresh times or shorter retention. Lower Brier error is better.
  Misses separate missing scores from scores at or below half. Replay also separates
  empty, short and single-class histories. A live abstention has no inferred cause.
- `command_check_estimate` tests two clues on retained command text, separately from
  the model. An agent running a plain `harness auth check` can be prompted to inspect
  an input block around a protected push or check the actual PR and head when a proof
  wraps a pinned merge. A filing of that kind in this project that did not meet the
  withdrawal target turns off the clue after the observation window, for the rest of
  seven days from filing. The frozen estimate uses only counterexamples known at the split.
  These estimates count opportunities, including filings with no recorded check or review
  level. They cannot measure prompts shown or prevented. The live clue requires local
  distillation, yields to answer evidence and skips high-bar tasks. The read-only command
  never files, delays or authorizes an operation.
- `observed` counts predictions and abstentions actually logged at filing. The existing
  local request journal adds a binding, a feature code, model version, suggested action
  and score in basis points when available. `settled` excludes unfinished or unresolvable
  outcomes. A score above half counts as a suggested recheck. No score is backfilled.
  A prediction logged in the same second as the first decision or after it remains unresolved.
  An earlier approval whose timestamp was overwritten by withdrawal also leaves the order unknown.
  `settled_by_review` groups graded records by the requirement captured at filing. A system-level
  or higher task or mandatory interrogation raises the bar. A missing record stays unknown.

An agent checking a command sees related refusals. Repeat advice requires the same project,
checkout, scope, literal command and fingerprint. A shared target alone cannot establish a repeat.
The dashboard counts manual decisions only when a terminal refusal is explicit.
At system level and above,
or when the project requires interrogation, challenge the precedent against the new target.
When the configured notification command accepted a pending request and the latest response and a majority of the last three outcomes in seven days
used the same registered channel without an intervening refusal, the agent may see a short receipt check before a second prompt. This is bounded by
the existing wait budget and fifteen minutes. Delivery never authorizes an action.

The first recorded denial remains a counterexample even after reconsideration. A tie in
timestamps cannot teach a prediction. The exact model requires a unanimous prior answer.
The adaptive model checks for family refusals first, then exact agreement, two related
approvals, or three unanimous answers in the same scenario. An unseen scenario abstains.
Read `holdout_perfect_with_both_classes` for the frozen test and `full_history_perfect` for
the harder all-history measure, which includes cold starts. With no prior data the first
question necessarily abstains. `routing_estimate` counts channel opportunities only, before
applying live task budgets and review requirements. Neither a predicted approval nor a
successful notification command proves the human saw a prompt.

The `observed_routing` section joins recorded deferrals to retained requests. Each request
counts once, against the earliest wait window. A reply in the same second has ambiguous
order. A late, missing or ambiguous reply does not count as an answer inside the window.
These are agent instructions, not measurements of human attention. For an expired approval,
check the actual result before asking again. The old approval cannot authorize another attempt.

### Before contacting the human

When an agent declares a request with `--command`, the tripwires read that command first. One they let
through files nothing: the agent is told that it needs no approval, and may still ask in words, without the
command. One they read as a red line, or as another scenario, is not filed under the name it was declared
as: the agent is told what it reads as, and the tool gate asks that when the command runs. Nothing runs
either way, and a declaration the human types is filed as written.

An agent that declares a single, literal `gh pr merge` with a numeric PR, a merge method and
a full `--match-head-commit` can prepare the tool's own request. The repository scope must
match what the tripwire reads. After the PR number, the method, optional repository and head
can appear in any order; reordering them between filing and execution is the same command.
This applies with local distillation on and ordinary shared-change policy. With counting
enabled, the command must also name the repository explicitly. A new prepared answer
cannot accumulate or become a standing grant. Older declarations keep their original meaning. The prepared
answer is for one merge in the original checkout: the command the gate runs for it consumes it, in any shape
that reads as the same repository, pull request, head and method. A fresh refusal holds for that request's
lifetime. Changing the head or the method needs a new decision.

A declaration that names a merge already on file in the project — asked by the gate or by a declaration, in
any checkout — is answered by that request and files nothing: it waits while that one waits, and is told
approved, with the yes left for the command, while that one's is unspent. A question prepared in another
checkout, one filed in a change freeze, and one answered in the client's own prompt are not reused that way.
See [Answering](#answering).

For a standard-review task, an agent declaring an explicit repository and PR without
a head can first get a reminder to verify the PR state and reviewed commit. This works
even on a first encounter. A resolved example in the same project and repository in
the last seven days suspends the reminder unless the requester withdrew it without
recorded answer evidence. Only matching ordinary declarations inform this check.
The reminder runs no command. It cannot pin a new commit on the human's behalf.
Use the normal gate for the verified command. The tool hook does not wait for this check.
`preflight_estimate.missing_head` separates first encounters from earlier evidence and
counterexamples. `observed_preflight.missing_head` links exact retries only. A later
pinned request is different, so an absent link cannot establish a saved interruption.

For an ordinary agent declaration, a documented refusal also stops an identical retry
in the same task and checkout for the request lifetime, including an explicit wait.
Without a task this needs the same named session. An expired wait is no evidence of refusal.

If another checkout or an earlier filing may already cover the work, check the actual result
first. The same check applies when two distinct commands among the last three outcomes for
the same merge or protected push target in seven days were withdrawn, including the latest.
Outcomes in the same second count as one batch. A batch counts only if all its outcomes
were withdrawals. The latest batch must include a command absent from an earlier qualifying batch.
A refusal in that window prevents learning a withdrawal pattern. A check runs no command,
creates no request and notifies nobody. The CLI returns 3. If still needed after verification,
repeat the exact request within 15 minutes for normal authorization. Explicit waits, high-bar
tasks, red lines, freezes and remote changes skip this early stop.

The same task in the same checkout also checks the actual PR result before repeating a literal,
head-pinned merge whose one-time answer was spent less than four hours ago. Spending says nothing
about success. Check the PR and its original head. A squash merge can have a different commit ID.
An existing denial still goes to the normal gate, even in the second it was recorded.
When an agent retries a pinned merge on its own after requesting it inside `harness prove`,
the same task and checkout can also get a reminder to check the earlier question and PR state.
The original question must still be pending for less than a day or have been withdrawn by its
requester less than fifteen minutes ago without evidence of an answer. The estimate counts
these matches under `prior_proof`. The reminder still comes first; once the agent runs the bare
command, the gate answers it from the wrapped one's request, because both read as the same merge
(see [Answering](#answering)).
Even without a previous request, the tool hook can ask the agent to inspect the PR first
when a proof command names the current standard-review task and ends in a single pinned
merge. A refusal on that target or a contrary proof example within the seven-day window
disables this hint. An exact retry within fifteen minutes uses normal authorization.
`preflight_estimate.proof_state_shape` counts matching commands and rapid withdrawals
before applying those live checks. `observed_preflight.proof_state` follows actual hints
and filings separately. Neither count establishes a saved interruption.
Only requester withdrawals with no recorded answer can teach the withdrawal check.
The `withdrawal_breakdown` in the estimate and follow-up distinguishes these from withdrawals
after an answer, confirmed automatic closures and unknown sources. Missing evidence of an answer
cannot establish that the human was undisturbed.

During an interactive retry the agent can get a receipt check instead of another form
or terminal instruction for up to 90 seconds. The channels use separate timers so a
restored form can appear immediately. `requests_with_repeat_terminal_held` counts
requests with repeated terminal guidance held back. When guidance resumes, concurrent retries check the
same receipt for up to five seconds from that offer. Checks never extend either window.
Both waits are bounded by the task budget. A Codex form answer does
not establish that an external notification works. Both retry clocks use bounded private
caches of digests and timestamps. They cannot give permission.

`preflight_estimate` replays historical opportunities before live policy, task, budget and
client checks. It shows subsequent withdrawals and answers separately. `observed_preflight`
counts distinct checks and requests with repeated form instructions held over seven days.
Its `repeat_check_events` counts extra seconds with the same check key, regardless
of whether the underlying evidence changed. It does not count human interruptions.
Its `follow_up` section tracks the first 15-minute window for each distinct check.
`filed` counts checks followed by a matching retained request, split into `answered`,
`withdrawn` and `unresolved` based on the first filing. `seconds_to_filing_total` sums the
intervals to those filings. The command, fingerprint, task, checkout, project and risk scope
must match. A filing in the same second has ambiguous ordering (`same_second`). A check
without a match is counted in `window_open` or `no_link_in_window` after the window closes.
Missing records, delayed requests and fewer form instructions cannot establish human time saved.
