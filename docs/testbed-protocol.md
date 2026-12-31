# The testbed provider protocol, version 1

[简体中文](testbed-protocol.zh-CN.md)

A **provider** is the bridge between harness and one system that a check runs against: a lane, a config
centre, a device farm, a supplier sandbox, a push channel. Every company has its own systems, so every company
writes its own providers. This page is the contract they are written against. Harness is one side of it,
and your bridge is the other. `harness testbed conform <provider>` checks a bridge against it.

The key words MUST, MUST NOT, SHOULD and MAY are used as in RFC 2119. The JSON Schemas are in the binary:
`harness testbed schema request`, `harness testbed schema response`, `harness testbed schema manifest`. What a
schema cannot say is written here, and the conformance kit checks what can be run.

Why this design, and what it is for: [H8](requirements/H8-verifiable-environments.md).

## Roles

| Role | What it is | What it owns |
|---|---|---|
| Harness | The caller | Which check needs what, the task, authorization of every operation that changes something, the evidence |
| Provider | An executable you write, declared in a manifest | Reading one system faithfully, and changing it only as asked |
| System of record | Your Kubernetes, config centre, device farm, supplier | The truth: values, versions, claims, effects |

A provider keeps no state of its own that another engineer would need. Claims, versions and anything an undo
needs live in the system of record, or in the effect id itself. Two engineers on two machines, each running
the same provider, MUST see the same world.

## Transport

- One process per request. Harness starts the manifest's `command` (split at white space). It writes one
  request as one line of JSON to standard input and closes it.
- The provider MUST write exactly one JSON object to standard output and exit 0. Anything else (no object, an
  array, two objects, a non-zero exit) is a transport failure, which harness reports with the last line of
  standard error.
- Standard error is for diagnostics. It MUST NOT carry secrets: harness shows its last line to people.
- The provider MUST answer within `deadline_s` seconds. Harness kills it after that, whatever it was doing,
  so a write MUST be atomic in the system of record: all of it applied, or none.
- The provider inherits harness's working directory and environment. Harness passes no secret: credentials
  come from the provider's own environment, as kubeconfig, a token file or a vault agent.
- A refusal is an answer, not a failure: `{"ok": false, "code": …, "error": …}` with exit 0.

## The manifest

`.harness/providers/<name>.toml` in the repository, or `providers/<name>.toml` in the engineer's home (the
repository's wins on the same name):

```toml
name = "lane"                        # letters, digits, - and _
command = "harness testbed serve k8s-lane --baseline staging"
protocol = 1                         # the version spoken; another is refused at load
dimensions = ["code", "route"]       # what it reads, among the eleven
ops = ["discover", "identify", "health", "claim", "unclaim", "prepare", "compensate"]
owner = "platform team"              # who answers for it
timeout_s = 60                       # the deadline it is given (0: 60)
[scenario]                           # every operation that changes something names one
claim = "shared-change"
unclaim = "shared-change"
prepare = "shared-change"
compensate = "shared-change"
```

The first word of `command` is a file beside the manifest when there is one, else a program on PATH.
`harness` there is the binary that calls it. An operation the manifest does not list is never sent. Every
`scenario` is one of `money`, `external-message`, `data-loss`, `exposure`, `publish`, `access`,
`shared-change` or `owner-decision`: harness asks for authorization under it before it sends the operation.

## Requests

| Field | Sent with | Meaning |
|---|---|---|
| `v` | every request | `1`. A provider MUST refuse any other with code `unsupported` |
| `id` | every request | Unique per call. A write seen again under the same id SHOULD be answered as the first time; it MUST NOT be applied twice (a conditional write that now fails as `conflict` keeps this) |
| `actor` | every request | The engineer's id. With `task`, what a claim or an effect is recorded under |
| `op` | every request | One of the nine operations |
| `provider` | every request | The manifest's name |
| `instance` | when one is meant | The lane, sandbox or pool. Empty: the one the task owns, which the provider reports first in `instances` |
| `task` | with a task | The harness task id |
| `deadline_s` | every request | Seconds to answer |
| `keys` | identify, observe | Fact keys. Empty means every fact; `prefix.*` means every key under the prefix, expanded by the provider |
| `if_version` | prepare | `key → version`. If any key moved, nothing is written and the answer is a conflict |
| `token` | unclaim, prepare, compensate | A claim's token, the fencing token of a write, or an effect's id |
| `params` | per operation | Below |

A provider MUST ignore fields it does not know. Version 1 grows only by adding optional fields.

## Responses

| Field | Meaning |
|---|---|
| `ok` | Whether the operation did what was asked |
| `facts` | `key → fact`, for identify and observe |
| `instances` | discover: every instance. identify: the one read, first |
| `claim` | claim: `{resource, token, expires}` |
| `effects` | prepare, act: `[{id, what, kind}]`, `kind` being `real` or `undo` |
| `needs_human` | `{owner, what}`: only a person can give what is missing |
| `conflict` | `key → version now`, when a conditional write found the resource moved |
| `satisfied` | observe: whether the condition holds now |
| `error` | With `ok: false`: why, for people |
| `code` | With `ok: false`: one of the codes below |

The following rules apply to every response, and harness refuses a response that breaks one:

- With `ok: false`, `code` and a non-empty `error` MUST be present.
- `conflict` MUST NOT come with `ok: true`, and comes with `code: "conflict"`.
- `needs_human` with `ok: false` comes with `code: "needs_human"`.
- A claim MUST name its resource and token.
- An effect MUST have an id and a kind of `real` or `undo`.
- Every fact key MUST begin with a dimension: `code`, `route`, `config`, `data`, `identity`, `client`, `ext`,
  `net`, `time`, `traffic` or `observe`, then a dot. A fact's `at`, when given, MUST be a time.
- observe answering `ok` MUST say `satisfied`, and claim answering `ok` MUST carry the claim.

Harness ignores fields it does not know.

## Facts and versions

A fact is `{value, version, at, provider, read}`, and only `value` is required.

- `value` is a string, and it MUST be read from the running thing, not from a label someone wrote. The commit a
  Deployment's pods run is a fact. The commit in a release note is not. While a rollout is not complete, the
  value says so (`abc1234 (rolling out: 1 of 2 updated)`) rather than the target.
- `version` is opaque and compared for equality only. It SHOULD be the system's own concurrency token:
  `resourceVersion`, an etcd revision, a config centre's MD5, a row version. With none, leave it empty. Harness
  then compares by value and says that a change that left the value equal is not ruled out.
- `at` is when it was read, in RFC 3339. Harness fills it in when it is absent.
- A value MUST NOT be a secret. Facts are sealed into evidence that the whole team reads.

## Operations

| Operation | Changes something | `params` | A successful answer carries |
|---|---|---|---|
| `discover` | no | — | `instances` |
| `identify` | no | `cell` (a matrix cell, `key → value`) | `facts`; `instances[0]` the one read |
| `health` | no | — | `ok` |
| `observe` | no | `until` (the condition, as the spec wrote it) | `satisfied`, `facts` |
| `claim` | yes | `resource` | `claim` |
| `unclaim` | yes | `resource`; `token` | `ok` |
| `prepare` | yes | `key`, `value`; or `resource` with `token` | `effects` of kind `undo` |
| `act` | yes | `scenario` and what it needs | `effects` (`real` for an action on a real system) |
| `compensate` | yes | `token` = an effect id | `ok`, no new effects |

- `observe` takes one sample and returns. Harness calls it again within the spec's window, and it MUST NOT
  block waiting.
- `prepare` with `if_version` MUST be conditional in the system of record itself, as a compare-and-set, a JSON
  Patch whose first operation tests the version, or a conditional update. A provider that reads, compares and
  then writes leaves a window in which another writer's change is lost.
- `compensate` MUST be idempotent: compensating an effect again changes nothing and reports no effect. An
  undo over a change someone else made since MUST be refused as a `conflict`, not forced.
- An effect id MUST be enough to compensate the effect later, from another process, after the provider was
  restarted. Encode what to restore in the id, or keep it in the system of record.

## Concurrency: no locks

Nothing in this protocol is a lock on one machine. Several engineers' tasks run against the same shared
systems at the same time, and a lock on a laptop protects nothing from the others.

1. **Isolate first.** Give each task its own instance where the system allows it: a lane, a colour tag, a
   tenant or a data prefix. Report the owner in the instance's fact, so that `isolate = "task"` can check it.
2. **Validate optimistically.** Harness reads every fact before the run and again after it. A run during which
   a version moved is void.
3. **Write conditionally.** `if_version` is checked by the system of record, and of two writers anywhere one
   gets `code: "conflict"` with the version now.
4. **Claim in the system of record.** A claim is written where everyone sees it, conditionally. Its token MUST
   only grow per resource (a fencing token), and a write under a token that is no longer the claim's MUST be
   refused.

## Errors

| Code | When | Retry |
|---|---|---|
| `unsupported` | The operation, the version or a parameter's value is not offered | no |
| `invalid` | A field is missing or malformed | no |
| `not_found` | The instance, resource or effect does not exist | no |
| `conflict` | A conditional write found the resource moved; `conflict` names the version now | after reading again |
| `held` | The resource is claimed by someone else | later, or another resource |
| `needs_human` | Only a person can give it; `needs_human` says who and what | after the person answers |
| `unavailable` | The system cannot be reached now | yes, with backoff |
| `refused` | The provider's own policy refuses it, for example a production target | no |
| `internal` | The provider failed in a way it cannot name | no |

The list is closed in version 1: a new code is a new version. `needs_human` is how a provider says the gap
is not technical: a supplier setting, an account, a grant. Harness drafts an ask to the named owner and
does not run the check.

## Security

- Harness passes no credentials. A provider runs with what its own environment grants, and SHOULD use an
  identity that can do no more than its manifest's operations need.
- Every operation that changes something is authorized by harness under the manifest's `scenario` before it is
  sent. A provider MAY refuse more on its own (`refused`), and SHOULD refuse writes to a production target.
- Nothing a provider prints, whether facts, `what`, `error` or standard error, may carry a secret. All of it
  can end up in evidence or on a screen.

## Conformance

`harness testbed conform <provider>` runs the kit and prints the level reached. A level is reported as run,
never as claimed by the provider.

| Level | What is run |
|---|---|
| L0 | The manifest loads: name, command, protocol, dimensions, a scenario for every operation that changes something |
| L1 | The protocol rules: an unknown operation and protocol 2 are refused as `unsupported`, a field it does not know is ignored. Then two identifies of one instance agree, value and version, and a second instance differs. Every response keeps the response rules |
| L2 | A prepare at a stale version is refused with `conflict`; of two claims of one resource one wins; a write under a stale token is refused |
| L3 | A prepared value is read back by identify, and compensating its undo effect restores the original |
| L4 | `act`, `observe` and `compensate` leave no effect behind, and compensating twice reports nothing new |

Run the kit against a test instance: L3 and L4 change it and then undo the change. Accept a company's bridge
at the level its checks need: L1 for a bridge that only reads, L2 for one that shares, L3 for one that
prepares, and L4 for one that drives real business actions.

## Versioning

Version 1 grows only by adding optional fields, which both sides ignore when they do not know them. A new
operation, a new code or a change of meaning is version 2. A manifest declares `protocol`, and a request
carries `v`. A provider refuses a version it does not speak, and harness refuses a manifest that declares one
it does not speak.

## Writing a bridge

[The bridge guide](bridge-guide.md) walks through these steps on a config centre, from a template that
reaches L3.

1. Choose the instance: what a task gets of its own, and how its owner is recorded in the system.
2. List the facts by dimension. For each, find where the running value can be read and what its version is.
3. Write `identify` first, and reach L1 with `harness testbed conform`.
4. Add conditional writes and claims in the system of record, and reach L2.
5. Add `prepare` and `compensate` with self-contained effect ids, and reach L3.
6. Write the manifest, with an owner and the scenario of each write. Register it once for the organization
   (`[org] providers`), or commit it to the repository.

There are four reference bridges. [The fake provider](../rust/tests/fixtures/testbed/fake-provider.sh), about
150 lines of POSIX sh, reaches L4. [The config centre template](../examples/testbed-config-centre/config-centre.sh)
reaches L3 on its stand-in. [The k8s lane bridge](../rust/crates/harness-bridge/src/k8s_lane.rs) reaches L3
through `kubectl` against a real API server with no nodes, and [the compose bridge](../rust/crates/harness-bridge/src/compose.rs)
reaches L3 on a docker snapshot (see [configuration](configuration.md)).

## Recovering an action after a lost reply

A v1 provider opts in with `recovery = true` in its manifest. It must support identify, act,
observe and compensate. Older providers keep their existing behavior. An action that specifies
a recovery fingerprint cannot run through a provider without this capability.

1. Set `params.operation` to a unique, stable client reference and `params.recovery` to the
   expected opaque target fingerprint. Both are non-secret strings of at most 128 bytes.
   Before the write, identify receives an empty token. Return the exact fingerprint in
   `observe.recovery` only when a later lookup by that reference is reliable.
   Identify must echo a selected instance. A declared value, a different provider or instance, or an unresolved human prerequisite cannot authorize a write or confirm cleanup.
2. Harness saves the open effect before calling act. The request ID is the reference. The
   provider must recheck its target and limits at the write boundary, deduplicate the reference
   in the system of record and return one real effect with that ID. A lost reply never authorizes
   another act. Local serialization only covers one task in one engineer home.
3. At session start (in a separate process) and on `harness brief`, Harness checks open tasks in this checkout. Recovery requests use the
   reference as token. Identify must verify the original binding independently of whether a
   new action would be eligible. Observe returns `observe.status`. Only `active` permits an
   authorized, idempotent compensation. Only `cleared` with `satisfied: true` closes the effect.
   A missing, ambiguous or conflicting observation requires follow-up. A later brief checks again.

Recovery is not a background service. Keep an independent cleanup path for time-sensitive effects.
The conformance probe cannot issue a recoverable action. Exercise it through an isolated task instead.

## Find an environment for a development task

A project can opt an item into discovery with `discover = true`. Set
`intent = ["regional rollout"]` alongside `when = ["regions/**"]` to start
read-only discovery before the first edit. A case-insensitive substring of the
task title or goal adds a match. Changed files still trigger their checks.

Use `harness testbed resolve` to inspect the plan and `harness testbed check`
to run matching discovery items independently of the full gate. No match,
a tie, a missing prerequisite or failed cleanup gives a nonzero exit.
The provider must echo the chosen instance on each identify. Among compatible
instances the fewest declared repairs wins. Split a matrix into individual
items. Only constrained provider keys can be prepared, with the provider's
normal authorization. The command receives HARNESS_TESTBED_INSTANCE,
HARNESS_TESTBED_TASK and HARNESS_TESTBED_FACTS (JSON observations keyed by
dimension and name). Verify the target inside the command too. Fix missing
conditions and repeat the check. The final gate reads the environment again.

The task brief refreshes discovery after edits. Before preparation, each
repair must satisfy its constraint and have a versioned reading. Check the
request's `if_version` before writing and return exactly one undo effect per
key. After compensation Harness identifies the same instance again and
compares the value against the original digest. An unresolved restoration
blocks another discovery check until the original effect is reconciled.
Before each preparation the ledger records the instance, field and digest of its original value. If the reply lacks a trustworthy undo token, later checks read the same field on that instance. Restore its original value before retrying. A request ID is never an undo token.
