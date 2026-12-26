# Writing a bridge for your company's systems

[简体中文](bridge-guide.zh-CN.md)

A check that runs against a shared environment needs a bridge to every system the environment is made of:
lanes, a config centre, a device farm, a supplier sandbox, a push channel. Harness ships the protocol and two
reference bridges. The bridges to your own systems are yours to write. This guide walks through one, a config
centre, from an empty file to a bridge that `harness testbed conform` accepts at L3.

The contract is [the testbed provider protocol](testbed-protocol.md), and this guide does not repeat it. Where
the two differ, the protocol is right.

## What you need

- A test instance of the system: a namespace, a sandbox tenant or a spare device. The conformance kit changes
  it and puts it back.
- An identity for the bridge that can do what its operations need and nothing more. It reaches the bridge
  through the bridge's own environment, as a kubeconfig, a token file or a vault agent. Harness never passes
  credentials.
- The template: [examples/testbed-config-centre](../examples/testbed-config-centre/config-centre.sh). It is a
  bridge in POSIX sh whose protocol half is done. The system is reached only through five `cc_` functions, which
  run a stand-in config centre until you replace them.

## Step 1: map your system to the model

Before writing code, fill in this table. Each row is a decision the bridge makes once.

| Question | Config centre (the template) | k8s lane (shipped) | Your system |
|---|---|---|---|
| What does a task get of its own (the instance)? | A namespace | A namespace labelled `harness.dev/lane` | |
| Where is the owner recorded, in the system? | The key `owner` | The label `harness.dev/task` | |
| Which facts, in which dimension? | `config.<key>` | `route.lane`, `code.<repo>` | |
| Where is the running value read, not a label? | The key's value as served | The pod template's commit, with the rollout state | |
| What is the version? | The key's own version | `resourceVersion` | |
| How is a write made conditional, in the system? | Compare-and-set on the key's version | A JSON Patch whose first operation tests `resourceVersion` | |
| Where does a claim live? | The key `harness.claim.<resource>` | An annotation on the namespace | |
| Where does an undo live? | The key `harness.undo.<key>@<version>` | In the effect id itself | |

Some hints for other systems:

- **A device farm:** the instance is a device pool or a reservation. Facts are `client.<app>` (the installed
  build, read from the device) and `client.os`. A claim is the farm's own reservation, with its id as the token.
- **A supplier sandbox:** facts are `ext.supplier` (`sandbox` or `real`, read from the endpoint actually
  called) and `identity.account`. A missing account setting is `needs_human`, addressed to the supplier
  manager.
- **A push channel:** `ext.push` is the gateway that is really configured. `observe` reads delivery receipts.
- **A database with test data:** `data.<premise>` is a count read by a query, with `fresh_s` on the spec. The
  version is the table's last-change marker when there is one.

## Step 2: start from the template

```bash
mkdir -p .harness/providers
cp examples/testbed-config-centre/config-centre.sh examples/testbed-config-centre/config-centre.toml .harness/providers/
harness testbed conform config-centre
```

As copied, it runs against the stand-in and reaches L3. The stand-in keeps its state in `state/` next to the
script: set `CONFIG_CENTRE_DIR` to a directory outside the repository, or ignore `.harness/providers/state/` in
git. Untracked files make the repository count as changed, and `bound = "task"` never matches uncommitted
changes. Now replace the five functions above the line, one at a
time, re-running the kit after each:

| Function | Contract | Typically |
|---|---|---|
| `cc_namespaces` | Every namespace, one per line; exit 2 when the system cannot be reached | `GET /namespaces` |
| `cc_keys NS` | Every key of a namespace; exit 1 when there is no such namespace | `GET /namespaces/NS/keys` |
| `cc_get NS KEY` | `VERSION VALUE`, nothing when absent; exit 1 no namespace, 3 no access | `GET …/KEY`, the version from its ETag or revision field |
| `cc_cas NS KEY EXPECTED VALUE` | Write only at `EXPECTED` (empty: absent); print the new version; exit 1 and print the version now on a conflict | `PUT …/KEY` with `If-Match: EXPECTED`; 412 is the conflict |
| `cc_health` | Exit 0 when the system answers | `GET /health` |

A shell bridge reads requests with `sed`, so a value must not hold a double quote. For production, write the
bridge in a language with a JSON parser. The protocol is the same, and the template is the list of things it
must do.

## Step 3: read faithfully

`identify` is most of a bridge, and the step where bridges go wrong without anyone noticing.

- **Read the running thing.** For a service, that means the commit its pods run, not the one in a deploy
  record. For a flag, it means the value as served to the instance, not the value in a pending change set. A
  bridge that reads a label makes a pass prove nothing.
- **Say when it is not settled.** While a rollout is under way, or a config change is published but not yet
  pushed, the value says so: `abc1234 (rolling out: 1 of 2 updated)`. Give the in-between state, never the
  target.
- **Give the system's version.** It is what makes optimistic validation exact. Without one, harness compares
  values, and says that a change which left the value equal cannot be ruled out.
- **Never name the task in a "none" value.** `isolate = "task"` is satisfied by a value that contains the task
  id. The k8s lane bridge first wrote `none (no lane is labelled harness.dev/task=T-…)`, and that passed isolation
  on a lane that did not exist. Write `none (no namespace is owned by this task)`.
- **Expand patterns.** `keys` may hold `config.*`, and empty `keys` means every fact.
- **No secrets.** Facts are sealed into evidence. A connection string with a password in it is not a fact.

Check the output by hand:

```bash
harness testbed identify config-centre --instance lane-a
harness testbed identify config-centre --instance lane-a --key config.owner
```

## Step 4: let the kit tell you what is wrong

`harness testbed conform config-centre` runs L0 to L4 and stops at the first level that fails. The last note
of that level says why:

| The note says | What to fix |
|---|---|
| `an unknown operation was not refused with code unsupported` | The fallback branch answers `ok`. Refuse with `unsupported` |
| `a request of protocol 2 was not refused` | Check `v` before anything else |
| `breaks protocol v1: ok is false and code is missing` | Every refusal carries `code` and `error`; see the table in step 8 |
| `fact x is in no dimension` | Prefix every key: `config.`, `code.`, `route.` … |
| `two identifies … disagree` | The version changes on every read (a timestamp, a request id). Use the system's revision |
| `instances a and b read the same facts` | `instance` is ignored; read the instance asked for |
| `prepare … at a stale version was not refused with a conflict` | `if_version` is not checked, or it is checked by reading and comparing; step 5 |
| `a second claim … was granted too` | The claim is not conditional; step 6 |
| `after compensate, identify read … not the original` | The undo does not restore, or restores from local state; step 7 |

`harness testbed schema response` prints the response schema, for a validator in your own tests.

## Step 5: write without locks

Several engineers run checks against the same config centre at the same moment, from different machines. A
lock on one machine protects nothing, so every write is conditional, and the system decides between writers:

| System | Conditional write |
|---|---|
| HTTP API with ETags | `If-Match: <version>`; `412 Precondition Failed` is the conflict |
| Kubernetes | A JSON Patch `[{"op":"test","path":"/metadata/resourceVersion",…}, …]` |
| SQL | `UPDATE … SET value = ?, version = version + 1 WHERE key = ? AND version = ?`; zero rows is the conflict |
| Redis | `WATCH key` … `MULTI` … `EXEC`; a nil reply is the conflict |
| etcd | A transaction comparing `mod_revision` |

On a conflict, answer `{"ok": false, "code": "conflict", "conflict": {"<key>": "<version now>"}, "error": …}`.
Harness reads again and decides. Never read, compare and then write unconditionally. That leaves a window in
which another engineer's change is lost.

## Step 6: claims and fencing tokens

A single-use resource, such as a test account, a device or a coupon batch, is claimed in the system everyone
reads. The template keeps `harness.claim.<resource>` = `<token> <holder>`, and `<token> -` when free:

- **Claim:** read the claim. If it is held, refuse with `held`, naming the holder. Otherwise write `token + 1`
  and the holder (`actor/task`) conditionally on the version read.
- **Unclaim:** only the current token may free it. Write `<token> -`, which keeps the counter.
- **A write under a token:** refuse it if the token is no longer the claim's. A holder whose claim was taken
  over cannot do harm.

The token only grows, so do not delete the claim key when it is freed. If your system has reservations with
their own monotonic ids, use those instead.

## Step 7: prepare and compensate

`prepare` changes the test instance (a key, an owner, a commit) and returns an effect of kind `undo`. That
effect holds the task until it is compensated.

- **Keep what to restore where any process can find it.** The template writes
  `harness.undo.<key>@<version>` in the config centre. The k8s lane bridge encodes it in the effect id. A file
  on the laptop that ran `prepare` is not enough: someone else may compensate after a restart.
- **Compensate is idempotent.** No undo record means it was undone already: answer `ok` and report nothing.
- **Do not overwrite someone else.** If the key is no longer at the version you wrote, someone changed it since.
  Refuse with `conflict`, which goes to a person, rather than force the old value back.

## Step 8: refuse with the right code

| The system said | Code | What harness does |
|---|---|---|
| 401, 403, no account, a setting only the supplier can change | `needs_human`, with `needs_human: {owner, what}` | Drafts an ask to that owner, does not run the check |
| 404, no such namespace or effect | `not_found` | Reports it |
| 409, 412, a version that moved | `conflict` | Reads again |
| Held by another holder | `held` | Reports who holds it |
| 429, 5xx, a timeout, a refused connection | `unavailable` | May retry later |
| A production target, an action your policy forbids | `refused` | Reports it |
| A missing parameter | `invalid` | Reports it |

The `needs_human` row is what turns "the environment was not ready" from a two-week surprise into an ask sent
in the first minute. Name the real owner, a team or a person. Never write "someone".

## Step 9: ship it

The manifest decides who can use the bridge and under what authorization:

- **`owner`** is who answers for the bridge, shown by `harness testbed list`.
- **`scenario`** is set per write. It is usually `shared-change` for a test instance. Use `money` or
  `external-message` for anything that reaches a real supplier or a real user.
- **`timeout_s`:** harness kills a slow bridge, so writes must be atomic in the system.
- **Where:** register it once for the organization, in the directory `[org] providers` of `engineer.toml` names
  (by default `providers/` beside the organization's operations). A repository may still commit its own to
  `.harness/providers/`, and an engineer may keep one in their home's `providers/`. The nearest file says how
  the bridge runs, but the organization's scenarios hold over it: a repository cannot lower `act = "money"`.

Then a check can name it:

```toml
[[dod.item]]
id = "timeout-config"
text = "The checkout times out at 30 ms in the task's namespace"
run = "sh e2e/checkout_timeout.sh"
provider = "config-centre"
[dod.item.env]
"config.owner" = { isolate = "task" }
"config.timeout_ms" = { equals = "30" }
```

`harness dod check` reads both facts before it runs the check, and reads them again after it. A check run on
another namespace, or one during which the timeout moved, does not pass.

The item can also use the bridge's writes: `claim = ["device-1", "device-2"]` claims them all or none,
`prepare = { "config.timeout_ms" = "30" }` sets the value before the run, and `act = { … }` takes one real
action once the environment is checked. Harness asks for each operation's scenario first, then undoes and gives
back everything after the run, whether it passed or not. What cannot be undone stays on the task's ledger and
holds the task. `harness task new` reads what each item needs as soon as the task starts, and drafts an ask for
every `needs_human` it gets, so a missing account is asked about in the first minute.

## Step 10: accept it in CI

Run the kit wherever the bridge changes, against the test instance, and fail below the level its checks need:

| The bridge only… | Required level |
|---|---|
| reads | L1 |
| is shared between engineers (claims, conditional writes) | L2 |
| prepares and undoes changes | L3 |
| drives real business actions | L4 |

A level is what the kit ran, never what a bridge says about itself. Keep the kit's output with the bridge's
release.

## Checklist

- [ ] The instance is the task's own, and its owner is recorded in the system.
- [ ] Every fact is read from the running thing, has a dimension, and carries the system's version.
- [ ] No value names the task unless the instance belongs to that task.
- [ ] Every write is conditional in the system itself.
- [ ] Claims live in the system, and their token only grows.
- [ ] An undo can be done by any process, after a restart, and is idempotent.
- [ ] Every refusal has the right code. `needs_human` names a real owner.
- [ ] No secret appears in facts, effects, errors or standard error.
- [ ] `harness testbed conform` reaches the level the checks need, in CI.
