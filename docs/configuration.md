# Configuration

[简体中文](configuration.zh-CN.md)

Three files, all TOML, all optional beyond what `harness setup` and `harness init` write:

| File | Scope | Written by | Committed |
|---|---|---|---|
| `$HARNESS_HOME/engineer.toml` | This engineer, every project | `harness setup` | No — it is the engineer's own |
| `$HARNESS_HOME/policy.toml` | This engineer's authorization policy | `harness setup` | No |
| `<repo>/.harness/project.toml` | One repository, every engineer | `harness init` | Yes |

`HARNESS_HOME` defaults to `~/.harness`. `harness doctor` checks all three and fails on a file that does not
load. Every default below is what you get when the key is absent.

- [engineer.toml](#engineertoml)
- [project.toml](#projecttoml)
- [policy.toml](#policytoml)
- [Notify: reaching the human](#notify-reaching-the-human)
- [Environment variables](#environment-variables)
- [Where state lives](#where-state-lives)

## engineer.toml

```toml
[engineer]
id = "ada-buildbox"          # unique per engineer; in every journal line and evidence record
name = "Ada"
role = "backend engineer"    # any role you can name: frontend, SRE, QA, data, mobile, architect ...
works_as = ""                # founder | ic | owner | lead | field | cio | device: `harness engineer as`
focus = ["go", "postgres", "payments"]
level = ""                   # display shorthand (e.g. P5); structured grade below
language = ""                # language for reports to people; empty follows the person
bio = ""                     # one line on how this engineer works

[engineer.grade]             # normative layer; ladder tops at P10 (company)
layer = ""                   # entry | task | module | system | cross_org | platform | company
label = ""                   # P5 … P10

# Channel grades by problem-domain × stack (optional)
# [[profiles]]
# domain = "payments"
# stack = "go"
# layer = "module"
# label = "P6"

# --- model tiers: which model does which kind of work -------------------------------------
[tiers.flagship]             # architecture, planning, review, hard debugging
agent = "claude"
model = "opus"

[tiers.flash]                # the bulk of execution: coding, tests, running, writing
agent = "claude"
model = "haiku"

[roles]                      # role → tier; add your own roles
architect = "flagship"
planner = "flagship"
reviewer = "flagship"
debugger = "flagship"
coder = "flash"
tester = "flash"
runner = "flash"
scribe = "flash"

[runners.claude]             # how to run an agent headlessly; {prompt} and {model} are filled in
command = ["claude", "-p", "{prompt}", "--model", "{model}"]
extra = []                   # arguments appended to every run

[runners.codex]
command = ["codex", "exec", "-m", "{model}", "-s", "workspace-write", "{prompt}"]

# --- reaching the human ---------------------------------------------------------------------
[notify]
command = ""                 # any program; see "Notify" below
timeout_seconds = 15

# --- authorization ---------------------------------------------------------------------------
[auth]
auto_after = 3               # approvals in a row before a standing grant; policy.toml can override per scenario
request_ttl_hours = 24       # an unanswered request expires
approval_ttl_hours = 4       # an unused approval expires (a red line's after 30 minutes at most)
native_prompt = "auto"       # Claude Code's own prompt: "auto" (only when you are there) | "always" | "never"
chat_approval = true         # `approve R-…` sent as a message of its own in the agent's chat is your answer
channels = []                # chat bridges allowed to relay your decisions; see "Notify" below
channel_identity = {}        # who speaks through a registered channel: { review-room = "Li Si" };
                             # recorded as approver or signer, and `unverified` when absent (#234)
protected_branches = ["main", "master", "trunk", "develop", "release", "release/*", "release-*", "prod", "production"]
                             # a push to these asks, and a force-push or a delete is a red line;
                             # the remote's default branch always counts

# --- environments ----------------------------------------------------------------------------
[environments]               # names of clusters, contexts, namespaces and hosts; globs
production = []              # e.g. ["eu-*"]: production, though the name does not say `prod`
local = []                   # e.g. ["prod-replica"]: never production, whatever the name says

# --- the stop gate ---------------------------------------------------------------------------
[stop]
enforce = true               # false: the stop hook only reports
max_blocks_without_progress = 3    # refusals in a row with no progress in between, then the task stalls; progress is
                                   # another open item, a changed tree or new evidence, not just any tool call
max_blocks_same_gaps = 10          # refusals against the same open items even with progress in between
max_blocks_per_turn = 12           # refusals since the human last wrote, whatever the reasons
advance_queue = true               # offer the next task once on an explicit queue request or without prompt or reply text

# --- the route checkpoint note (M3, #257) -------------------------------------------------------
# A note, never a refusal: the post-tool-failure hook asks for a one-line `harness checkpoint -m`
# when the same normalized command fails this many times in a row with no file edit in between,
# or when the time since the last checkpoint exceeds this share of the time left at that checkpoint
# (never less than min_minutes). A checkpoint resets both counters; one note per run, one per checkpoint.
[route]
enabled = true
same_command_failures = 3    # consecutive failures of one command (whitespace-normalized, credentials redacted)
checkpoint_fraction = 0.25   # share of the time left at the last checkpoint before the time note fires
min_minutes = 30             # floor of that interval, in minutes

# --- the human's messages --------------------------------------------------------------------
[inbox]
require_triage = true
max_chars = 4000             # a longer message is stored truncated

# --- reports -----------------------------------------------------------------------------------
[report]
enforce_on_stop = true       # check the final reply
advisory_reply_style = false # true counts ordinary reply style issues without requiring a rewrite
audience = ""                # who usually reads the reports: lead, quality, programmer ...; empty: nobody in particular
lint_over_chars = 800        # short replies still need meaningful names for IDs
lead_max_chars = 200         # the conclusion must fit in this; a paragraph below it may run to three of these
max_chars = 6000
max_highlights = 5           # bold key points: more than this and nothing is key
check_hedging = true         # flag vague hedging ("probably", "mostly done", "基本完成") in the opening conclusion

[brief]
max_chars = 2400             # budget of the session brief
mode = "default"             # "default" (recorded layout) | "trimmed" (must-have fields first; RSI-008)

# --- memory ------------------------------------------------------------------------------------
[memory]
auto = true                  # propose memories and lessons locally
backend = "auto"             # "auto" | "files" | "openviking" (| "mem0" reserved, experimental)
recall_in_brief = true        # false: the session brief sends no search
recall_limit = 3              # hits shown in the brief's Recall: line (0: none)

[memory.openviking]
url = ""                     # empty: use what the `ov` CLI is configured for; http:// or https://
api_key_env = "OPENVIKING_API_KEY"
config_file = ""
timeout_seconds = 4
# https:// needs curl on PATH; files remain the source of truth either way.

# --- task recall (default: lark-cli + local corpus; docs/task-recall-bridge.md) ---
[task_recall]
provider = "auto"
suggest = "harness task-recall bridge"
index = "harness task-recall bridge"
timeout_seconds = 8

[loopx]
mirror = true                # add every new task of a bound project to its LoopX goal

# --- closed-task archive (enterprise knowledge base) ---------------------------------------------
# On `harness done`, publish a closed-task snapshot when configured.
# Built-in Feishu/Lark: backend = "lark-cli" (needs lark-cli on PATH, authenticated).
# Custom: set command (stdin JSON + HARNESS_EKB_* env); command wins over backend.
# See docs/ekb-lark-cli.md and docs/data-organization.md
[archive]
on_close = true
backend = ""                 # "lark-cli" for built-in publisher
command = ""
timeout_seconds = 60

[archive.lark]
parent_position = ""        # preferred: wiki node where closed-task docs land
# folder_token = ""         # or --parent-token for a folder
# wiki_token = ""
doc_format = "markdown"
as_identity = ""
dry_run = false

# --- evidence ----------------------------------------------------------------------------------
[retention]
evidence_days = 100          # 100 is the floor (three calendar months can last 92 days): a smaller number is raised to it

# Optional: copy each finished evidence record off this machine (#181). Off while target is empty.
# `dir:/path` writes a local directory; anything else is a shell command that gets the payload on stdin.
[mirror]
target = ""                  # e.g. "dir:/mnt/backup/harness-evidence" or a copy command
on_write = true              # mirror each record as it is sealed

# --- what sessions leave behind ----------------------------------------------------------------
[resources]
auto_reclaim = true          # give back processes, containers and worktrees once their session or time is over
disk_percent = 90            # say so once when a disk harness works on is this full; 0 never does
load_per_core = 2.0          # the same for the five-minute load per core
memory_percent = 90          # the same for the memory in use, cached files not counted

# --- lanes: tasks worked on in the background --------------------------------------------------
[lanes]
most = 0                     # how many work at once on this machine; 0 goes by the time mode of the task
orca = true                  # let Orca make the worktree and show the lane, when the front session runs in Orca

# --- updates -----------------------------------------------------------------------------------
[update]
auto = true                  # false on any engineer of this machine stops it for the one binary they share
after = ""                   # "@ada": wait until that engineer's human vouches for a release (docs/updates.md)

# --- harness drive -----------------------------------------------------------------------------
[run]
max_iterations = 6
time_limit = "2h"

# --- operations: yours, and where the organization's are ----------------------------------------
[org]
tools = "~/org-pack/tools.toml"   # its [tools.*]; a relative path starts at the engineer's home
providers = "~/org-pack/providers" # testbed bridges registered once for everyone; by default providers/ beside tools when tools names a directory

[tools.vpn-up]
run = "sudo wg-quick up office"
about = "Bring the office VPN up"
```

The tiers are the token-efficiency lever. A tier is any agent CLI and any model: point `flash` at a local
model, a cheaper provider, or a different agent tool altogether. `harness route` shows the mapping in force,
and `harness doctor` warns when a tier's runner is not on `PATH`.

## project.toml

```toml
[project]
id = "payments"              # stable across machines; names the evidence and inbox of this project
name = "Payments"
base = ""                    # the branch changes are measured against; empty: the remote's default branch

# Org-tier pack git (skill bodies); harness manages checkout — see docs/data-organization.md
# [packs]
# remote = "git@example.com:org/acme-packs.git"
# rev = "2026.12.18"
# [domains]
# ids = ["payments", "acme-payments"]
# [stacks]
# ids = ["go"]

[gates]
verify = "make verify"       # the one command that says this tree is good
timeout_minutes = 30
interrogate_layers = []      # optional high-bar layers (e.g. ["system", "cross_org", "platform"] or ["2-2", "3-1", "3-2"]) requiring `harness interrogate`
require_block_recommendation = false  # require `--recommend` on `harness task block` so escalations carry options/defaults

# Extra inputs of the verification cache key (#105): a changed input forces the check to run again.
[[gates.input]]
kind = "toolchain"           # "toolchain" or "command": run `value` in the repo root, hash exit code + stdout
value = "rustc --version"

[[gates.input]]
kind = "file"                # hash the file's content; missing is its own state, not empty
value = "Cargo.lock"

[[gates.input]]
kind = "env"                 # hash an env var's value (unset is its own state); secret-looking names are ignored
value = "RUSTFLAGS"

[dod]
disable = []                 # generic items to switch off here, e.g. ["pushed"] for a repository with no remote

[priority]
ladder = ["incident", "exposure", "gate", "hygiene"]   # highest class first; the default when absent

# How deeply a change is verified, by what it touches. Neither level is declared by default.
[risk.low]
path = ["docs/**", "*.md"]   # a change to nothing else runs these checks instead of the gate
run = "make docs-check"

[risk.high]
path = ["payments/**"]       # a change to any of these runs these checks on top of the gate
run = ["make e2e"]
level = "integration"        # and a passing `[[dod.item]]` at this test level or above: unit, integration, api, e2e

[lanes]
limit = 2                    # background lanes at once: lowers what the time mode or the engineer allows

# What a time mode allows here; a number left out keeps the built-in one. More lanes or less time for checks asks the human.
[time.sprint]                # overdue, blitz, sprint, standard, deep, open
lanes = 2                    # background lanes at once
wait = "10m"                 # for the human's answer, before taking a route that can be undone
checks = "30m"               # for the checks marked `further`; never more than 30% of the time left

# What a yes to a credential is good for, before the human says otherwise. The default is what stands here.
[secrets]
for = "task"                 # once, task, today, a duration (2h) or a time (18:30); never past the task
commands = "one"             # or any: every command of the task

[planning]
enabled = true               # suggest planning when useful. Existing review requirements remain in force

# Record summaries of allowed actions by default. Recording less needs the human.
[audit]
on = true
days = 30
megabytes = 5

# Artifacts kept with a recorded gate or check run (#265). Each entry is a glob from the repository's
# root (`**` spans directories, `*` stays inside one; `!` in front leaves files out again). After a gate
# or check run, files matching one that were written during the run are kept with its record; files
# already there before the run began are not. A file over 64 MB or a run over 256 MB in total is
# listed in `artifacts_not_kept` with the reason. Taking a path off the list asks the human first.
[evidence]
artifacts = ["dist/**", "reports/report.html", "!dist/tmp/**"]

# Change freeze windows: during them standing grants do not count and a matching action asks again
# or is refused, with the reason and the end time. Removing or loosening an accepted window asks.
[[freeze]]
from = "2026-12-24T00:00:00+08:00"    # ISO 8601 with an offset or Z; or a wall clock with `timezone = "+08:00"`
until = "2026-12-26T00:00:00+08:00"   # exclusive
reason = "Year-end release freeze"
mode = "ask"                           # ask (default) or deny
scenarios = ["shared-change"]          # optional; absent = every scenario
targets = ["pull-request-merge:*"]     # optional globs over the scope; absent = every target

# Extra Definition-of-Done items for every task in this repository.
[[dod.item]]
id = "api-tests"
text = "Backend API tests pass"
run = "make test-api"
level = "api"                     # optional: which test level it is
when = ["api/**", "server/**"]    # only for changes that touch these paths
further = false                   # true: may be left out, and is said to be, when the time for further checks is spent

# One a named person or role has to sign off (#234): with no `run` the sign-off alone closes it;
# with a `run` both the run and the sign-off must hold. They sign in their own terminal or a
# registered channel with `harness dod attest sre-accept --evidence "…"`; an agent cannot.
[[dod.item]]
id = "sre-accept"
text = "Report reviewed by the SRE owner"
signer = "the SRE owner"

# An architecture rule: a check that proves itself. It runs on `bad`, which has to fail, and on `good`, then on `path`.
[[dod.item]]
id = "layer-domain"
text = "The domain layer does not import infrastructure"
run = "npx --no-install depcruise {path}"
path = "src/domain"
bad = "tests/architecture/bad"
good = "tests/architecture/good"
when = ["src/domain/**"]

# One that must pass on something named: the values are read first, and on anything else it is not run.
[[dod.item]]
id = "hil-rev-b"
text = "Hardware-in-the-loop tests pass on board revision B"
run = "make hil"
on = { hw = "B" }                                     # what the run must be about
read = { hw = "cat /sys/firmware/devicetree/base/revision" }   # how each value is read: never stated

# A check on a verifiable environment (H8): constraints per fact, read by `read` commands and a provider.
[[dod.item]]
id = "book-with-addon"
text = "A rate with the add-on can be booked on the supplier sandbox"
run = "sh e2e/book_with_addon.sh"
provider = "lane"                                     # .harness/providers/lane.toml reads what `read` does not
read = { "data.rows" = "sh e2e/count_rates.sh" }
[dod.item.env]
"code.*" = { bound = "task" }                         # every service runs this task's commit
"route.lane" = { isolate = "task" }                   # a lane of the task's own, shared with nobody
"data.rows" = { at_least = 1, fresh_days = 1 }
"ext.supplier" = { equals = "sandbox" }
"client.app" = { one_of = ["oldest-supported", "latest"] }   # one run per cell: $HARNESS_TESTBED_CLIENT_APP
"observe.order" = { within_s = 300, until = "addon present" }

# What a check does to its environment around the run (H8): all through the provider, each operation
# authorized first, and everything given back and undone afterwards, whether the run passed or not.
[[dod.item]]
id = "delivered-everywhere"
text = "A message reaches the oldest and the newest client"
run = "sh e2e/delivery.sh"
provider = "devices"
claim = ["phone-old", "phone-new", "tablet"]          # all of them, or none: two of three are given back
prepare = { "config.push" = "sandbox" }               # set before the run, put back after
act = { send = "hello" }                              # a real action once the environment is checked
# A check that must never be cached: it talks to the network, needs secrets or changed API endpoints, or has side effects.
[[dod.item]]
id = "smoke"
text = "Staging smoke test passes"
run = "make smoke"
live = true                       # never cached, never remembered, never joined in flight: always runs

# Parts of the verification gate that cache per part while the files they read stay the same.
[[gates.part]]
id = "docs"
run = "make docs-check"
reads = ["docs/**"]
# live = true                     # a live part always runs; non-live parts still cache per part

# What is due although nobody asks: `harness upkeep` lists it and never runs it (see docs/fundamentals.md).
[[upkeep]]
name = "restore rehearsal"
every = "90d"                # days or weeks; due when no passing run of `check` is on record within it
check = "scripts/restore-rehearsal.sh"

[[upkeep]]
name = "certificate of shop.example.com"
until = "2027-03-01"         # in place of `every` and `check`
before = "30d"               # due this long before the date (the default)
who = "the platform team"    # optional, with either form: whom to ask

# The project's operations: `harness tools` lists them, `harness x <name>` runs them, recorded.
[tools.deploy-staging]
run = "make deploy-staging"
about = "Deploy the current commit to staging"
kind = "release"             # logs | monitoring | release | rollback
args = "[SERVICE=<name>]"    # what it takes, in words
dry_run = "make deploy-staging DRY_RUN=1"   # `harness x --dry-run deploy-staging`: changes nothing, asks nothing
rollback = "undo-staging"    # the operation that undoes it; a release without one is listed with a warning

[tools.undo-staging]
run = "make undo-staging"
kind = "rollback"

[tools.prod-migrate]
run = "make migrate-prod"
about = "Apply pending migrations to production"
scenario = "data-loss"       # cannot be undone: needs the human's yes
scope = "prod-database"

# Project-specific irreversible actions. A project rule can ask or deny, never allow.
[[auth.rule]]
id = "prod-ssh"
scenario = "data-loss"
command = '^ssh\s+(?:\S+@)?prod-'    # `^`: the program ssh, not the word in a commit message
scope = "prod"

[environments]
production = ["shop-eu"]     # names that are production here; a project can add, only engineer.toml can exempt

[state]
dir = ".harness/tasks"       # ignored since 0.2: task records live in the engineer home only;
                              # old checkouts with this path are still excluded from `committed`

[sync]                        # ignored since 0.2: records are never committed or pushed; use
                              # `harness task export` / `harness task import` to move one
auto_commit = true
auto_push = true
message = "chore(harness): {action} {task} — {summary}"

[core]
path = ["src/trade/service/**/*.go"]                  # the paths whose dependencies are the human's to decide
dependency = ['^\s*import\s+".*/supplier', "client\\.New\\("]   # a line of a core path that matches one is a dependency
chain = ["src/report/**/*.go"]                        # paths that owe a call chain and no dependency question

# Problem domains and stacks this repo participates in (see docs/skills-and-levels.md).
[domains]
ids = []                     # e.g. ["hotel-distribution", "payments"]

[stacks]
ids = []                     # e.g. ["go", "typescript"]

[org.ladder]                 # display map; normative layers still use English ids
id = "alibaba-p-series"
entry = "入职门槛"
task = "P5"
module = "P6"
cross_module = "P7"
cross_org = "P8"
platform = "P9"
company = "P10"              # formal top of the ladder

[org.ladder.aliases]         # ByteDance comparison column — not official
task = "1-2"
module = "2-1"
cross_module = "2-2"
cross_org = "3-1"
platform = "3-2"
company = "4-1"

# Separate git repo of org packs — see docs/data-organization.md
[packs]
remote = ""                  # git remote of the org-packs repo
rev = ""                     # tag or commit on the org-packs repo
```

`harness packs sync` fetches `remote` at `rev` into the engineer home read-only
(`packs/org/<project-id>/<rev>/`); `harness doctor` reports whether the pinned copy is synced and
its `manifest.toml` valid, and `harness brief` loads the packs named by `[domains].ids` and
`[stacks].ids` inside its character budget. An org pack is content only: a manifest that declares
rules, tools or grants is refused. → [data organization](data-organization.md#org-pack-commands)


`when` limits an item to tasks that changed a matching path. "Changed" means everything that differs —
committed or not — from where the branch left the default branch, or, on the default branch itself where that
point sits on `HEAD` and shows nothing, from where the task began. So an item keeps applying after the work is
committed and pushed, on a feature branch and on the default branch alike, and a branch that merges the default
branch to stay current is not held to the upstream files it took in. Without `when`, an item applies to every
task. A task made in one checkout and worked on in another is measured there after `harness task move --here`
(→ [concepts](concepts.md#task)).

A merge does not change that. Once the default branch holds all that the checkout stands on, a task answers for what
its commits had over the default branch just before the merge, for each of its pull requests, and not for what others
merged meanwhile. Of a branch that was squashed into the default branch, or rebased there, every file counts that both
its own commits and the new ones on the default branch changed. Work that was given up or amended away before the
merge does not come back, unless others changed the same file.

Which commits are the task's is read from git's log of the checkout (`git reflog`) and from the runs recorded for the
task. They are the ones made here, the ones a branch here was moved on to before the default branch had them, and the
ones harness ran something on. Where that does not settle it, everything since the task began counts: when it worked
on the default branch itself, when nothing is known of its work, and when the log has a gap, begins later than the
task, or may have lost lines because the task is older than thirty days. While the checkout stands on commits that the
default branch does not hold, its branch alone counts, and not what an earlier one brought in.

For a task in one repository, `reviewed` skips review when a complete checkout log and recorded runs show
only fast-forwards from the remote default branch and the working tree is clean. The skip explains why there
is nothing to attest. Other gates still apply. A local commit, even one already pushed, keeps the usual checks.

`[tools]` is how a team gets one discoverable entry point for its operations — deploys, migrations, log
queries, test accounts — instead of a wiki page of shell snippets. Every run is recorded as evidence, and
operations that cannot be undone go through authorization like anything else.

The same table can stand in three files: the organization's (`[org] tools` in `engineer.toml` names it), the engineer's
and the project's. What an entry runs comes from the nearest file that says it, the project's first. A `scenario` adds up:
a nearer file can ask for more and never for less. `harness tools` shows where an entry comes from and what it stands in
front of.

A `scenario` holds for the command too, not only for `harness x`: an agent that types `make migrate-prod` itself is asked
the same question. The exact `dry_run` is let through. The command is recognized by its beginning, as it was declared; with
its options in another order it is not, and only the built-in rules still look at it. Several commands in one `run` are not
recognized when typed, and `harness tools` says so: put them in a script. Taking a `scenario` out of `project.toml` asks
you first. The organization's file changes in its own repository: an agent does not edit the copy in use, and when that
copy cannot be read, the one last read stays in force.

`[core]` names the paths whose dependencies are the human's to decide: a `path` is a glob from the
repository's root, a `dependency` a regular expression tried against one line at a time. An edit that adds
or removes a line matching one there is asked about like an action that cannot be undone — once per edit;
three yeses in a row make a standing grant for that one line, scoped `core-path:<file>#<digest>`, so
three different lines never add up to a grant for the project. A line written by a shell is judged at
every stop and by `harness done`, with the same coverage the edit reads: an approval, a standing grant,
or the human's own message triaged as a decision for the task (`--kind decision`, naming the file). During a
`[[freeze]]` window an edit does not count standing grants and asks again; the stop still counts them, so
work begun before the window can be finished. While
any dependency line is uncovered, the Definition of Done carries a `core-deps` item and the task cannot
close. Answer one line with
`harness auth request owner-decision "<file>: <line>" --scope core-path:<file>`, or write a wider grant
yourself: `harness auth grant owner-decision --scope core-path` (every core path) or `--scope
core-path:<file>` (one file). A project-wide grant made by counting before scopes named a line
(`core-path@<project>`) is kept on record and not honoured; `harness doctor` names it. A repository that
declares nothing is asked nothing.

Code changed under a `[core] path` also needs its **call chain** in the handoff, with or without `dependency`; so does
code under a glob of `[core] chain`, which owes the chain and nothing else — no dependency line of such a path is put to
a person. Taking a glob out of either list is a weakening the human answers, and the accepted rule holds until they do.
Under `## Call chain`, write `Entry: POST /orders, limit 3 s` and a table `hop | from → to | group | strength | timeout |
retries | on failure | basis`, one row for every call that leaves the process. Hops made at the same time share a
`group`. `basis` is a run (`E-…`) or a file. `strength` is `strong` when nothing on the way from the entry to the call
catches its failure and `weak` when something does; `unknown: <who knows>` where it cannot be read. Every hop hangs off
the one place the request starts, and where the trace stops the section carries one line per hole:
`Not followed: <what> — <who knows>`. The item `chain` fails on an empty cell, on calls that can take longer than
the limit, on retries in more than one layer, on a caller nothing reaches and on a hole with nobody named, and names the
hop. `harness chain` draws the table as a graph with its holes; `harness chain --against <file.py>:<function>` reads
Python and names where the code and the table disagree. `[dod] disable = ["chain"]` turns it off.
→ [why, and what it cannot show](requirements/M6-call-chains.md)

`[evidence] artifacts` lists paths whose files a recorded gate or check run keeps with its record without
anyone naming them: each entry is a glob from the repository's root (`**` spans directories, `*` stays
inside one, `!` in front leaves files out again). After the run, files matching one that were written
during it (their modification time is at or after the run began) are copied into the record's
`artifacts/`; a file that was already there before the run is not this run's artifact. A file over
64 MB, or files of one run over 256 MB in total, are listed in `artifacts_not_kept` with the reason
rather than dropped in silence. Adding a path only keeps more and takes effect at once; taking a path
off the list weakens the accepted contract and asks the human first, and the accepted paths stay in
force until the human agrees. → [Evidence](concepts.md#evidence)

`[[owners.area]]` says which team owns which directory tree (`owner = "payments"`, `path = ["payments/**"]`,
one glob or a list). When a change touches two owners or more, the task's Definition of Done gains an
`owners` item: the handoff needs an `## Owner map` section with one row per owner touched
(`behavior | owner | consumers | decider | evidence` — see the `business-architecture` playbook), with no cell
left open: what nobody knows yet is `unknown:` and how to find out. Only a table is a map; a list under the heading is not read. A blank cell, a bare `unknown` or `unknown:` with nothing after it fails and names the row and column, as does a row whose owner cell is blank; `unknown: ask finance` passes. Changed files that no area covers are named, not refused. A
project that declares no areas is asked nothing, and `[dod] disable = ["owners"]` switches the item off.
`harness bootstrap --boundaries` drafts the areas from a CODEOWNERS file, for you to check and put in; it writes nothing.
→ [Org layers](org-layers.md)

A `[[dod.item]]` with `path`, `bad` and `good` is an **architecture rule**. `run` holds `{path}`, and is run on the
violating sample first, then on the clean one, then on the code. When it passes on `bad` or fails on `good`, the item
fails and says that the rule is not proven: a rule that reads nothing would otherwise pass for ever. Use the tool your
project has. `harness bootstrap --boundaries` knows import-linter, dependency-cruiser, go-arch-lint, deptrac, packwerk
and ArchUnit by their configuration, and [the examples](../examples/architecture/project.toml) do without a tool.

`[priority] ladder` is the project's precedence ladder for task `severity`, highest class first. The default
is `["incident", "exposure", "gate", "hygiene"]`; a project may list its own classes (lowercase words, no
duplicates, at least one). `--severity` must name a class on the ladder, and every class above the ladder's
last one (`hygiene` by default) requires `--severity-evidence "<the fact>"`. `harness doctor` prints the
ladder in force, the session brief prints it with the gate-conflict rule, and `harness board` sorts by class
first. → [Priority ladder and severity](concepts.md#task)

`[risk.low]` and `[risk.high]` take a `path` (globs from the repository's root, `!` in front leaves files out
again) and a `run` (commands), one or a list each. A level missing either is not declared. `[risk.high]` can take a
`level` beside `run` or in its place: a passing `[[dod.item]]` at that test level or above, whose `when` matches the change.
→ [Verify as deeply as the change is risky](concepts.md#project)

### `.harness/tools.toml` — how this repository builds, tests and deploys

`.harness/tools.toml` is the tool manifest (M14): the toolchains a machine needs and the steps that
set up, build, test and deploy. `harness bootstrap` detects it from files such as `go.mod`,
`Cargo.toml`, `package.json` and the Makefile and `harness bootstrap --write` writes it once; from
then on it is reviewed and versioned with the code. `harness tool generate` writes the plain `sh`
scripts and skills under `.harness/tools/` from it, and `harness tool check` names a generated file
that was edited by hand.

```toml
version = 1

[[toolchain]]
name = "go"
need = ">=1.27"            # >=X, X (that prefix) or =X.Y.Z; empty constrains nothing
check = "go version"       # empty: `<name> --version`
learned_from = ["E-20261218-aaaaaa", "E-20261218-bbbbbb"]   # optional: the two runs that showed the need

[[step]]
name = "test"
run = "make verify"
timeout = "30m"
after = ["build"]          # optional: steps that run first
check = "test -f done"     # optional: when it passes the step is skipped (--force runs it anyway)
```

- **Toolchain failures seen twice become a declaration.** A recorded run whose output says a command
  was not found (`sh: protoc: command not found`, exit 127) or that a toolchain's version is too low
  (`go: go.mod requires go >= 1.22 …`, `requires rustc 1.85 or newer`, …) is read with fixed
  patterns. The same finding in two runs of a task becomes a candidate in `harness evolve list`
  (`--kind toolchain`) and the research queue, naming the toolchain, the constraint and both runs.
  `harness evolve keep <id>` (with the human's yes) writes the `[[toolchain]]` entry with
  `learned_from`; `harness evolve revert <id>` puts it down and the same evidence is not proposed
  again. `harness tool declare --name <name> [--need <constraint>] --runs <run> --runs <run>` does
  the same directly. It only declares: nothing is installed. Once declared, the session brief and
  `harness doctor` say what this machine lacks, and the generated `check` script fails fast at the
  top of every step.
- **The stop gate wants the two runs.** When a recorded command fails and later passes on the same
  commit, the gate asks for one of: `harness tool learn --failed <id> --passed <id> --what "…" --run
  "<command>"` (writes a step with `learned_from`), `harness tool change --failed <id> --passed <id>
  --what "…" [--file <path>]` (records a change to the tool, naming both runs; the named file must
  have been written after the failing run), or `harness tool note <failed> <passed> --because "…"`
  (it was the code). Touching `.harness/tools.toml` or a script without naming the runs no longer
  answers the gate.
- **Only recorded runs count.** `harness prove` and `harness verify` write evidence; a failure
  nobody recorded is invisible to the patterns.
- → [M14](requirements/M14-learned-toolchain.md)

### The k8s lane bridge

A lane is a namespace labelled `harness.dev/lane=<name>`, owned by the task in `harness.dev/task=<task id>`. A
service is a Deployment: its repository is `harness.dev/repo` (else its name), its commit the pod template's
`harness.dev/commit` (else its image tag). Declare it once:

```toml
# .harness/providers/lane.toml
name = "lane"
command = "harness testbed serve k8s-lane --baseline staging --context staging"
dimensions = ["code", "route"]
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "platform team"
[scenario]
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
```

`identify` reads what a request from the task's lane reaches: the lane's Deployment, else the baseline's, marked
`(baseline staging)`, and `(rolling out: …)` while a rollout is not complete. `bound = "task"` binds only the
repositories the task changed, an abbreviated commit of seven or more digits counting as the commit; uncommitted
changes are never deployed, so they never match. Every write is a JSON Patch whose first operation tests the
object's `resourceVersion`: the API server is the arbiter, and of two writers on any machines one gets `conflict`.
A task id longer than a label value may be (63 characters, as a forked task's is) is labelled by its digest and
written whole in the annotation `harness.dev/task`. `prepare` and `compensate` of `code.<repo>` wait for the rollout,
up to half the provider's `timeout_s`.

To try it against a real API server without a cluster,
[k8s-real.sh](../rust/tests/fixtures/testbed/k8s-real.sh) downloads etcd, `kube-apiserver`,
`kube-controller-manager` and `kubectl` into a directory, starts them on this machine, seeds a baseline and two
lanes, and writes a kubeconfig and a manifest there:

```sh
rust/tests/fixtures/testbed/k8s-real.sh /tmp/k8s       # prints the kubeconfig and the manifest
cp /tmp/k8s/lane.toml .harness/providers/lane.toml
KUBECONFIG=/tmp/k8s/kubeconfig harness testbed conform lane
rust/tests/fixtures/testbed/k8s-real.sh /tmp/k8s stop
```

There is no kubelet: no pod ever runs, so its Deployments have `replicas: 0`, whose rollout the controller manager
completes. On a cluster with nodes, `conform` sets the first service of the first lane to `conformance-target`:
give that service its commit in the pod template's `harness.dev/commit`, so the rollout restarts an image that
exists. Written in the image tag, it asks for an image that does not, and stays `rolling out`.

### The compose bridge

The laptop counterpart of the k8s lane bridge. An instance is a docker compose project, as
`docker compose ls --all` lists it; the task that owns it is the label `harness.dev/task=<task id>` on its services
(a project name is lower case, a task id is not, so the name cannot carry it). A service's repository is the label
`harness.dev/repo` (else the service's name), its commit the label `harness.dev/commit` (else its image tag):

```toml
# .harness/providers/compose.toml
name = "compose"
command = "harness testbed serve compose"
dimensions = ["code", "route", "config"]
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "the owner of this machine"
[scenario]
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
```

`route.lane` is the project's name, with `(task <id>)` when a task owns it. `code.<repo>` reads `not running (exited)`
for a service whose containers are not running, never the commit it ran last. `config.<service>.<VAR>` is the
environment value the container runs with, read only when the key is named exactly: an environment holds secrets,
and `config.*` reads none. A fact's version is each container's id and start time, which only recreating or
restarting it changes. `prepare` sets `code.<repo>` (the image tag or the label) or `config.<service>.<VAR>` by
writing an override file and running `docker compose up -d --no-deps <service>`; its undo effect carries what to
restore, and an undo over a value that moved since is refused as `conflict`. Docker has no compare-and-set, so every
write takes the project's lock (a directory made with `mkdir`), reads the versions inside it, then writes: of two
sessions on the laptop, one gets `conflict`, and a `docker compose up` run by hand in between is not seen. Claims are
a file beside the override, with a fencing token that only grows. All of it lives in `.harness-compose/<project>/`
under `--project-dir`, else under the compose project's own directory: add `.harness-compose/` to `.gitignore`. A
daemon that does not answer is `unavailable`; a socket this user may not open is `needs_human`, from the owner of
this machine. `--docker` names the program, and `--snapshot <file>` reads and writes a JSON file shaped like
`docker compose ls` and `docker inspect` instead of docker, for trying a spec.

### The contract is accepted, not just read

This file says what "done" means here, and an agent can edit it. So each engineer remembers the terms it
accepted for a checkout — `[gates] verify`, `[dod] disable`, every `[[dod.item]]` (its samples too) and `[[auth.rule]]`, every `[[owners.area]]`, every `[[upkeep]]`, every `[[freeze]]`, and
the `scenario` of every `[tools.<name>]` — and treats a change that **loosens** them (another `verify` command, a
check, tripwire, owner area, `[[upkeep]]` item or freeze window removed or changed, an operation's approval dropped, a generic item switched off) as a question for the human. Until it is approved the accepted terms stay in force
and the task cannot close; a change that only tightens applies at once. You accept a file as it stands with
`harness init --accept`. → [Authorization](authorization.md#the-project-contract)

## policy.toml

See [Authorization](authorization.md#tuning-it). `harness auth policy` prints the policy in force;
`harness auth policy --edit` opens the file.

## Notify: reaching the human

`[notify] command` is any program. For each event it receives one JSON object on stdin and the same fields
as `HARNESS_EVENT_<FIELD>` environment variables:

```json
{
  "kind": "approval",
  "title": "Approval needed: Data or history is destroyed (protected-branch:main#baadb3a010)",
  "body": "git push --force origin main\n\nRead by harness:\n  Target: main ...",
  "urgent": true,
  "engineer": "ada-buildbox",
  "engineer_name": "Ada",
  "project": "payments",
  "task": "T-20260301-add-retry",
  "request": "R-20260301-a1b2c3",
  "at": "2026-03-01T09:30:00Z"
}
```

| `kind` | When |
|---|---|
| `approval` | An irreversible action is waiting for your yes — or the question was withdrawn |
| `blocked` | A task cannot move without you, with exactly what is needed |
| `stalled` | An agent stopped making progress on a task |
| `grant` | A standing grant was created |
| `late` | The checks a task owes usually take longer than the time left: cut the scope or move the deadline |
| `parked` | The agent paused, cancelled or set aside a task on its reading of one of your messages — quoted, with the command that takes the task up again |
| `done` | A task was closed: the outcome, the commit it was verified at, the evidence, anything waived or not run |

`urgent` is true for what waits on you: approvals, stalls, too little time to verify, and a block on a task that is short of time. In the
environment it is the word `true` or `false`.

One line is enough for most channels:

```toml
[notify]
# macOS (the title and the body go in as arguments: read out of the environment, some text makes osascript fail)
command = "osascript -e 'on run argv' -e 'display notification (item 2 of argv) with title (item 1 of argv)' -e 'end run' \"$HARNESS_EVENT_TITLE\" \"$HARNESS_EVENT_BODY\""
# Linux desktop
# command = 'notify-send "harness" "$HARNESS_EVENT_TITLE"'
# any webhook that accepts JSON
# command = 'curl -fsS -X POST -H "Content-Type: application/json" --data-binary @- "$MY_WEBHOOK_URL"'
```

With no command configured, events are only journaled, and you see approval requests in the conversation.

A chat bridge that also relays your decisions **back** — it runs `harness auth approve` when you answer from
your phone — must be one you registered: list its name under `[auth] channels`, and have the bridge set
`HARNESS_HUMAN_CHANNEL` to that name. An unregistered name is ignored, and so is a registered one when the
command comes out of an agent's shell.

### Business decisions in Orca

An owner can choose a plan without granting permission to carry it out. A registered desktop channel
needs `[auth] channel_identity` set to the engineer ID or name for `desktop`. A channel without an
identity cannot choose. A direct terminal choice is also available to the owner.

1. The agent runs `harness decision propose --task TASK --question "Which window?" --option "09:00" --option "16:00" --evidence "Two slots remain"`.
   Use the full task ID. The first option is the recommendation. Use `--due` with an ISO timestamp
   to override the task deadline. An identical proposal returns the same record. Editing the options,
   deadline or evidence for a pending question invalidates old snapshots.
2. The owner selects in Orca or reads `business_decisions` in `harness board --json` and runs
   `harness decision choose --id ID --revision REVISION --option "09:00"`.
   After a lost reply, refresh the board and inspect the receipt. Selecting the same answer returns
   that receipt. A conflicting answer is refused.
3. The owning agent sees the selection in the task brief, then runs
   `harness decision claim --id ID --receipt RECEIPT` in its task session. A claim has one winner. The task must be assigned to that session.
   Check existing permissions before acting. If the worker stops, inspect target state before any
   retry. No automatic second claim is issued. After a handoff, the new task session must read back
   target state and use `harness decision result --reconcile` without replaying the operation.
4. Use the claim’s random `evidence_label` for EVIDENCE_LABEL. After a handoff, use the new session’s
   reconciliation label shown by `harness brief`. The previous worker’s readback is no longer valid. Run `harness prove --task TASK --label EVIDENCE_LABEL -- COMMAND` against the target and record
   `harness decision result --id ID --receipt RECEIPT --status succeeded --result "Observed outcome" --evidence E-ID`.
   Use `failed` for failure. The worker must supply intact evidence from this task after claiming.
   Success requires a passing readback. The evidence check cannot determine whether the command
   actually observes the intended target. Review the linked evidence.

## Environment variables

| Variable | Meaning |
|---|---|
| `HARNESS_HOME` | The engineer home (default `~/.harness`). A different home is a different engineer. Hooks name no home: they inherit this from the environment the agent tool was started from, so a second engineer under the same OS user sets it there. When it is not set there, a session working in its own temporary home points the stop gate at that home (→ [the stop gate and a session's own home](#the-stop-gate-and-a-sessions-own-home)) |
| `HARNESS_HOOKS=off` | Silence every hook (the kill switch) |
| `HARNESS_HOOK_TIMEOUT` | The seconds a hook may take, as the tool's own file says it (harness wrote that number there). It is the budget a hook answers in: a gate that runs out of it refuses, and any other event passes and says what it did not record. Set it where a hook was wired by hand, or where the file was edited afterwards. A test that starts `harness hook` directly, with no tool cutting it off, sets it beside `HARNESS_PATIENCE` |
| `HARNESS_UPDATE=off` | No automatic [updates](updates.md) |
| `HARNESS_PROJECT` | Treat this directory as the project, instead of discovering it from the working directory |
| `HARNESS_HUMAN_CHANNEL` | Set by a chat bridge that relays the human's decisions; counts only when the name is listed in `[auth] channels` |
| `HARNESS_NOW` | Pin the clock (ISO 8601) — for tests and replays. No time passes on it: a page that leaves out what git is slow to tell waits for git instead, ten minutes for each question |
| `HARNESS_PATIENCE` | The least number of seconds harness waits for git, for a lock that another harness process holds, and for most other programs it starts, such as `ps`, `lsof` or your notify command — for tests, and for a machine that is so busy that `git` takes seconds to start. Without it each of these has a limit of its own, from half a second to a minute, and harness goes on without the answer |
| `HARNESS_HOUSEKEEPING` | `off`: hooks give nothing back and do not look at disk or load — for tests and replays |
| `HARNESS_APPLICATIONS` | Where app bundles are looked for (default `/Applications`) — a seat points it at an empty directory |
| `HARNESS_BIN` | Where the agent plugin's launcher (`bin/harness`) finds the binary, when it is neither where `install.sh` puts it nor on `PATH` |
| `HARNESS_SESSION`, `HARNESS_DELEGATED`, `HARNESS_DRIVEN`, `HARNESS_ROLE` | Set by harness for the processes it starts; not for you to set |

The installer reads `HARNESS_VERSION`, `HARNESS_INSTALL`, `HARNESS_INSTALL_DIR`, `HARNESS_BIN_DIR`,
`HARNESS_REPO`, `HARNESS_RELEASE_URL` and `HARNESS_REF`; see `install.sh --help`.

### The stop gate and a session's own home

`AGENTS.md` tells a test or an experiment to use a temporary `HARNESS_HOME`, and such a session
exports it for each command it runs (`harness task …`, `harness prove -- …`, `harness auth …`).
The stop hook does not run per command: it runs in the agent's own long-lived process, where
`HARNESS_HOME` is unset, and by default reads `~/.harness/engineers/<name>`. It would then answer
"no task in hand" and "no run recorded" for records that live in the session's temporary home.

So a command that runs in an adopted checkout with a non-default `HARNESS_HOME` and a session
(`HARNESS_SESSION`) writes two small files:

- `<repo>/.harness/local/gate-home/<session>.json` — a pointer, per checkout and session, never
  committed (`local/` is ignored);
- `<engineer home>/gate-home/<checkout>/<session>.json` — a binding inside the pointed-to home,
  written by the same command, naming the same home, machine home, project id, checkout digest
  (git dir digest, like `tasks/focus-<checkout>`), root and session.

The stop gate (and every hook event of that checkout's session) then reads the engineer home the
pointer names, for the whole event, as a command with that `HARNESS_HOME` would. The pointer is
input from a repository that can be edited, so it is honoured only when:

- the pointer and the binding inside the named home agree field for field;
- the named directory is a real engineer home: `<machine home>/engineers/<name>/engineer.toml`;
- neither the home nor its machine home is `~/.harness`, inside it, inside the checkout, or inside
  the repository's git directory — so a forged pointer in an untrusted repository cannot send the
  gate to the human's real home or to a fake home the repository planted;
- the project id, checkout digest, root and session match this checkout and this session — so
  another project's or another session's pointer is refused.

With `HARNESS_HOME` set in the hook's own environment (the agent tool was started with it) that
home is used as before and a pointer is ignored. With no pointer at all the default home is read
as before. A negative answer from the stop gate (and the prompt line when no task is in hand)
names the home the gate read and why — the default home, the pointed-to home, or the default home
with the pointer that was ignored and the reason — so a mismatch is visible instead of silent.
Nothing is written to the default home by a session whose commands run with its own `HARNESS_HOME`.

## Where state lives

```text
$HARNESS_HOME/                    the engineer (mode 700; not in any repository)
  engineer.toml  policy.toml  auth.json
  contracts/<place>.json          accepted project contracts of a place (git common dir), one entry
                                  per checkout under checkouts/<checkout> (locked merges); an old
                                  place-level record seeds its own checkout only
  tasks/<task>/task.json          the task record (one directory per task; the only place task records live)
  tasks/<task>/HANDOFF.md         the handoff
  tasks/<task>/asks.json          what somebody else has to do (when the task has asks)
  tasks/focus-<checkout>          the task in hand in one checkout (git-dir digest, empty when none)
  tasks/focus                     legacy single focus; read only when no focus-<checkout> exists
  memory/<name>.md
  lessons.jsonl
  distilled.jsonl                 what `harness session distill` proposed, and how far it read (mode 600)
  evidence/<project>/<day>/<id>/  meta.json, output.log, artifacts
  evidence/<project>/seals.jsonl  the digest chain over every record
  mirror-queue/pending.jsonl      records a failed mirror will retry
  evidence/<project>/<day>/sessions/<session>.jsonl, <session>-agent-<id>.jsonl
                                  transcripts: the session's, and those of its subagents
  sessions/<project>/<session>.json
                                  a session's record; _unplaced/ has the ones of no known repository
  inbox/<project>.jsonl
  journal/<month>.jsonl
  leases.json
  calls/<digest>                  when a `git worktree add` or a `docker compose up -d` began: the time of the
                                  file; one older than a week goes when the next is written
  projects.json                   the project registry (schema harness.projects/v1, mode 600): one entry
                                  per registered project — id, name, roots (absolute paths), last_seen;
                                  written under a lock by `harness init` and `harness project add`
  current-project                 the id of the current project, one line (mode 600); written by
                                  `harness project use <id>`, removed by `harness project use --none`
  projects/<project>/             per-project engineer state (e.g. the LoopX binding)
  projects/<project>/checkouts/<checkout>/
                                  per-checkout DoD state (git-dir digest, like tasks/focus-<checkout>):
                                  dod-cache.json  passed checks by tree content, merged under a lock
                                  dod-last.json   the last DoD verdicts in this checkout
                                  gates.json      the detected verification command of this checkout
  projects/<project>/dod-cache.json, dod-last.json, gates.json
                                  legacy shared files; read once as a seed by the checkout of the
                                  task their dod-last.json names (or the main checkout), never
                                  trusted by a sibling checkout and never deleted
  gate-home/<checkout>/<session>.json
                                  the binding of a session's stop-gate pointer: this engineer home
                                  was the one the session's commands ran with (mode 600)

<repo>/.harness/
  project.toml                    the project contract                          committed
  local/                          session state, caches, backups                ignored
    gate-home/<session>.json      the pointer: which engineer home this checkout's session reads
```

Code and documents are committed and pushed, so any machine can continue. Task records and handoffs are
never committed: they live only in the engineer home, and `harness task export` / `harness task import`
move one to another machine or engineer as a portable bundle. Everything that can be regenerated stays local.
