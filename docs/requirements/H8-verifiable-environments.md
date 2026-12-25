# H8 · Verifiable environments for OTA and IM

[简体中文](H8-verifiable-environments.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.5 |
| Tracked by | [#316](https://github.com/Danceiny/harness/issues/316), [#236](https://github.com/Danceiny/harness/issues/236), [#189](https://github.com/Danceiny/harness/issues/189) |
| Read against | `2f5b21d`, 2026-12-25 |

**A run already records what it was made on, read rather than declared, and a check can refuse a pass from
anywhere else. That covers one value compared for equality. An OTA booking or an IM delivery depends on ten
services, a lane, a supplier account, a data premise, a device matrix and a push channel. None of that can be
stated today, prepared through a common interface, watched over a window, or undone after a real action.**
This page is the plan for those two kinds of product. Each difficulty has a row, each row has the part of the
environment that answers it, the system bridged for it, and how a pass proves it reached that target.

## Requirement and scope

A claim about an OTA site or an IM product is verified only where it can fail, against the object it is about,
and the record shows both. Harness does not build the environment. It states what each claim needs, asks a
bridge to provide and identify it, refuses to run where the identity does not match, and keeps what was
identified, observed and undone on the record.

The [benchmark case](../case-hotel-benefits.md) is an OTA task. Four of its rows are environment failures:

- row 5: a supplier account setting, the real cause, found on day 24;
- row 6: the one real check, an order that carries benefits, never possible while thousands of synthetic ones ran;
- row 8: eight queries hit the default environment, a deploy went to the wrong data centre, a service fell back
  to the default cluster;
- row 9: a premise unchecked, with 16 hotels qualifying for the headline filter.

In scope:

- Two product kinds, OTA (search, quote, book, pay, supplier confirmation, fulfilment) and IM (send, deliver,
  push, read receipt, multi-device sync, large groups).
- The model of an environment, the bridge protocol, and the record.

Out of scope:

- Writing the bridges of a particular company: they go into org packs ([meta harness](../meta-harness.md)).
- Running load tests or a device farm.
- Who may approve a real order ([H5](H5-irreversible-by-scenario.md)).
- Retention of the record ([H2](H2-evidence-retention.md)).
- Reclaiming local processes ([H3](H3-reclaimed-environments.md)).

## Design

### How it works today

- `harness prove --on-read KEY=COMMAND` runs the command in the root, takes its first line as the value and records
  it on the run as read. `harness prove --on KEY=VALUE` records a value as declared, not read.
  `harness evidence show` prints both, marked.
- `harness dod add --on KEY=VALUE` makes a task item require a cited passing run with that value. An attestation
  citing a run made elsewhere is refused.
- A project `[[dod.item]]` with `on` and `read` reads each value before running. A mismatch fails without
  running. The cache key includes the values wanted. Changing `on` or `read` is a weakening that waits for the
  human.
- `harness bootstrap --environments` lists what the repository already holds (test scripts, compose services,
  fixtures) and which rungs of the ladder have none. It reads names only.
- `harness lease add` holds a local process, path or container for a task. `harness ask add` sends an early
  ask to whoever owns something. `harness x` runs declared operations under authorization.

### The difficulties, one row each

#### OTA

| # | Difficulty | Where it bit | What answers it |
|---|---|---|---|
| O1 | The oracle is the supplier: its inventory, rates and account settings. A sandbox behaves unlike production | Case row 5 | The `ext` dimension names the mode (`real`, `sandbox`, `replay`). A sandbox pass never closes a `real` item. A supplier setting that is wrong returns `needs_human`, which becomes an ask at once |
| O2 | Data is live and decays: rates move, stay dates must lie in the future, a fixture is stale next month | Case row 9 | The `data` dimension carries premises with a count and an expiry. A failed premise stops the plan before anything runs |
| O3 | The only meaningful check is irreversible and costs money: a real order, payment, cancellation, penalty | Case row 6 | `act` with a declared scenario (H5) and a registered `compensate`. The task cannot close until the compensation is confirmed |
| O4 | The chain is long and shared: ten services in three languages, lanes, colouring, routing rules. Nobody can say what the environment runs | Case row 8 | The `code` dimension is a version vector, bound to the task's own commits. The `route` dimension is proven by a marked probe that has to come back from the lane |
| O5 | Caches and indexes are asynchronous: a failure may be "not yet", a pass may be a stale cache | — | `observe` polls within a deadline and records every sample. That is not retrying a failure |
| O6 | Configuration, flags and experiments are outside Git: one commit behaves differently | — | The `config` dimension: flag values and experiment buckets read from the config centre into the fingerprint |
| O7 | Production data cannot be used, and masking removes the trait that triggers the bug | Case row 9 | A data premise states the trait (for example, a hotel with an agreement benefit), not the source. A data bridge must show the premise holds on what it prepared |

#### IM

| # | Difficulty | What answers it |
|---|---|---|
| I1 | One claim needs several parties present at once: two accounts, three devices, the server | A spec has named parties. Each party is a set of dimensions, acquired together or not at all |
| I2 | Client versions are not ours: store review, no recall, many old versions in the field. The server must hold for the oldest supported one | The `client` dimension takes a set (`oldest-supported`, `latest`). A spec expands into a matrix, one instance and one record per cell |
| I3 | Push is external and best effort: APNs, FCM, vendor channels, quotas, killed background processes | The `ext` dimension for the push channel. `observe` reads the delivery receipt within a deadline. Sandbox and production push are recorded apart |
| I4 | Real time and the network: reconnects, weak networks, ordering, duplicates. Bugs live in timing | The `net` dimension (latency, loss, a cut) prepared by a network bridge and read back. The profile is on the record |
| I5 | Scale exists only in production: a fan-out to 10 000 members, presence storms | The `traffic` dimension. A canary bridge prepares a share, observes metrics against a baseline over a window, and its `compensate` is the rollback |
| I6 | End-to-end encryption: the server cannot see content, so observation moves to the device | The `observe` dimension names the device log as the source. A server-side read cannot stand in for it |
| I7 | State lives on the device: database migrations, upgrade paths such as v1 straight to v3, history | A data premise on a device: a device prepared from a snapshot that carries the history, identified by the snapshot's digest |

#### Common to both

| # | Difficulty | What answers it |
|---|---|---|
| C1 | Shared environments are contaminated: someone else deploys into the lane or uses the account | `acquire` and `release` on every shared resource, held as a lease with an expiry |
| C2 | Identity is read, then the run starts: the object can change in between | Identify again after `observe`. A difference voids the run. A resource that cannot be held exclusively is marked so on the record |
| C3 | The environment needed to prove a claim costs ten times the feature. In the case, all code had a first version on day 1 and the rest was waiting | Resolve the plan before work starts. A dimension that no provider satisfies is a gap, and its ask goes out in the first minute |

### The model

An environment is a value in eleven dimensions. A claim's spec constrains some of them. A provider satisfies
some of them.

| Dimension | Question | OTA | IM |
|---|---|---|---|
| `code` | Which artifacts run | Image digest of each of ten services | Server build, client build |
| `route` | Which instances a request reaches | Lane, colour tag, cluster, data centre | Gateway node, region |
| `config` | Flags, settings, experiment buckets | Config centre keys, A/B bucket | Rollout switches, protocol version |
| `data` | Which data, which premises, until when | Hotels with a benefit, future stay dates | Accounts with history, a 10 000-member group |
| `identity` | Whose account, how much quota left | Supplier test account and its settings | Account pool, push tokens |
| `client` | Which client on which device | App, H5, mini program | iOS and Android, old and new, real devices |
| `ext` | External dependency: real, sandbox, replay, mock | Supplier, payment | APNs, FCM, vendor push, SMS |
| `net` | Latency, loss, cuts | Rarely | Weak network, network switch, reconnect |
| `time` | Clock and dates | Stay dates, rate calendar | Offline duration, message expiry |
| `traffic` | Share and scale | Canary share, load | Fan-out, presence |
| `observe` | Where the result is read | Order state, logs, metrics | Delivery receipt, device log, traces |

Five objects:

| Object | What it is | Where it lives |
|---|---|---|
| Provider | A bridge. Its manifest says which dimensions it satisfies, which operations it supports, each operation's scenario, and its owner | An org pack, catalogued once for the organization (H1) |
| Spec | What one claim needs, per dimension | `.harness/project.toml` or a task item, under the contract |
| Instance | One resolved environment, with a lease | The engineer home, with the task |
| Plan | Acquire, prepare, identify, run, act, observe, compensate, release | The task record |
| Fingerprint | The value of each constrained dimension, each with the provider that read it and when | Sealed into the run's record |

`under_test` today is a fingerprint with one source (a shell command) and one constraint (equality).

### Specs: constraints, not only equality

```toml
[[dod.item]]
id = "book-with-benefit"
run = "sh e2e/book_with_benefit.sh"

[dod.item.env]
"code.*"        = { bound = "task" }            # every service runs this task's commit for its repository
"route.lane"    = { acquire = true }            # a lane held for this task
"data.hotel_with_benefit" = { at_least = 1, fresh_days = 1 }
"identity.supplier" = { acquire = true, premise = "benefit_enabled" }
"ext.supplier"  = { equals = "sandbox" }
"observe.order" = { within_s = 300, until = "benefit_tag present" }
```

| Constraint | Example | What it stops |
|---|---|---|
| Equals | `client.os = "iOS"` | What `on` does today |
| One of, or a range | `client.app` one of `oldest-supported`, `latest`; `fw >= 2.1` | Version ranges and compatibility matrices |
| Bound to the task | `code.*` bound to the task | The case's row 8: a service running another commit |
| Premise | `data.hotel_with_benefit >= 1`, fresh for a day | Checks running on data that cannot trigger the path |
| Mode | `ext.supplier = "sandbox"`, or `"real"` with a scenario | A sandbox pass presented as a real one |
| Window | observed within 300 s until a condition | Waiting for eventual consistency told apart from retrying a failure |

A spec with a set expands into a matrix. Every cell is its own instance and its own record, and the item passes
when every cell passes. The cache key is the tree plus the spec: a tree proven against the spec stays proven,
and a changed tree runs again, as project items with `on` do today.

### The bridge protocol

A provider is an executable. It reads one JSON request on stdin and writes one JSON response on stdout. The
protocol is versioned. This is how the LoopX bridge already works: the kernel stays one binary with no
runtime, and a bridge can be written in any language and shipped in an org pack.

| Operation | Does | Reversible | How harness treats it |
|---|---|---|---|
| `discover` | Lists instances: free lanes, idle devices, accounts | Read only | Called freely |
| `identify` | Reads the instance's value in each dimension asked | Read only | Goes into the fingerprint. Only read values count |
| `health` | Says whether the instance is usable now | Read only | Unusable is a reason, not a failed check |
| `acquire`, `release` | Holds and gives back a shared resource | Yes | A lease: expires, released before the task closes |
| `prepare` | Brings the instance to the spec: deploy branches, load data, set flags, install a build, shape the network | Usually | Each step registers its undo |
| `act` | Drives the business scenario: an order, a message | Maybe not | Authorized per scenario (H5). Registers its compensation |
| `observe` | Reads results over a window until a condition or the deadline | Read only | One record with every sample. Never a retry of a failure |
| `compensate` | Undoes what `act` did: cancel, refund, delete | Yes | The task cannot close until confirmed. It is recorded too |

```json
{"v": 1, "op": "identify", "provider": "lane", "instance": "lane-t42",
 "task": "T-…", "deadline_s": 60, "dimensions": ["code.search", "route.lane"]}
```

```json
{"ok": true,
 "facts": {"code.search": {"value": "sha256:…", "at": "2026-12-25T08:00:00Z"},
           "route.lane":  {"value": "t42",       "at": "2026-12-25T08:00:00Z"}},
 "lease": null, "effects": [], "needs_human": null}
```

- `needs_human` names an owner and what is missing, such as a supplier account without the benefit enabled.
  Harness turns it into an ask (A10) and leaves the item open. The agent does not route around it.
- Each operation declares its scenario in the provider's manifest. Harness does not guess from arguments, as
  with `[tools.x] scenario` today.
- A bridge that fails does not block work. It blocks evidence. No fingerprint, no pass. This keeps the
  existing fail-open decision.

### The two plans

#### OTA: a rate with an agreement benefit can be booked

| Part of the environment | System bridged | Interface used | How a pass proves it reached the target |
|---|---|---|---|
| Ten services at the task's commits (O4) | Release platform, image registry, k8s | `prepare` deploys each branch into the held lane. `identify` reads back each image digest | Each digest maps to the task's commit for that repository. One mismatch, no run |
| The lane and its routing (O4, C1) | Service mesh, colouring, registry | `acquire` a lane. `identify` sends a marked probe | The probe's echo names the lane and every hop. The default environment cannot answer it |
| Flags and experiment buckets (O6) | Config centre, A/B platform | `prepare` sets, `identify` reads, undo restores | Values on the record. The test identity sits in the bucket asked for |
| Hotels with a benefit, future dates (O2, O7) | Test data factory, database branch or snapshot | `prepare` loads. `identify` counts the premise | Premise count of at least 1 and not expired, before the check runs |
| Supplier test account (O1) | Account pool, `harness secret` | `acquire`. `identify` reads account settings. A wrong setting returns `needs_human` | The setting is on the record. A wrong one is an ask on minute one, not day 24 |
| Supplier in sandbox, then real (O1, O3) | Supplier sandbox or replay, the real supplier | Sandbox: `act`, `observe`. Real: `act` after approval, with `compensate` = cancel | Sandbox and real records are kept apart. The real item closes only with a real order and its confirmed cancellation |
| The order shows the benefit (O5) | Order service, logs | `observe` within 300 s | Every sample on the record. A timeout fails with the samples, not a silent retry |

#### IM: a message to a large group reaches old and new clients, and read state syncs

| Part of the environment | System bridged | Interface used | How a pass proves it reached the target |
|---|---|---|---|
| Three parties: sender, receiver, the receiver's second device (I1) | Device farm, emulator pool | `acquire` all three or none. `prepare` installs builds | Each device's build number and OS read back |
| Oldest supported and latest client (I2) | Internal distribution, store builds | Matrix: one instance per cell | One record per cell. The item passes when all pass |
| Accounts, one in a 10 000-member group (I1, I7) | Account pool, data factory, device snapshots | `acquire`. `prepare` from a snapshot with history | Group membership and the snapshot digest on the record |
| Weak network on the receiver (I4) | toxiproxy, `tc`, the farm's network shaping | `prepare` a profile. `identify` reads it back | The profile in effect, read during the run |
| Push via APNs sandbox (I3) | Push test channel, vendor channels | `observe` the delivery receipt | Receipt id and time. Sandbox and production push never mixed |
| Delivered and read on device (I6) | Device log collection | `observe` within a deadline | Events read from the device, not from the server |
| Fan-out at scale (I5) | Load platform, canary platform | `prepare` a share. `observe` metrics against a baseline. `compensate` = rollback | The window, the samples and the baseline on the record. Rollback recorded if taken |

### Bridges to build, by kind

| Kind | Typical systems | Dimensions | Main operations |
|---|---|---|---|
| Artifacts and deploys | Image registry, k8s, release platform | `code` | identify, prepare |
| Topology | Mesh lanes, colouring, service registry | `route` | acquire, identify |
| Configuration | Config centre, flags, A/B platform | `config` | prepare, identify |
| Data | Test data factory, database branches, snapshots | `data` | prepare, identify |
| Identity | Account pool, `harness secret` | `identity` | acquire, release |
| External sandboxes | Supplier, payment, push, SMS | `ext` | identify, act, observe, compensate |
| Clients | Device farm, emulators, browser grid, internal distribution | `client` | acquire, prepare |
| Network | toxiproxy, `tc` | `net` | prepare, identify |
| Time | Clock control, fixture date rolling | `time` | prepare |
| Traffic | Load platform, canary platform | `traffic` | prepare, observe, compensate |
| Observation | Logs, metrics, traces, device logs, order and message state | `observe` | observe |
| People | Owner directory, ask channels | — | handles `needs_human` |

### Integration levels

A provider states the level its conformance run reached, not the level it claims.

| Level | Means | Proven by |
|---|---|---|
| L0 | Declared | The manifest parses |
| L1 | Identifies | Two reads of one instance agree. A read of another instance differs |
| L2 | Holds | Two concurrent acquires never get one resource. An expired lease is released |
| L3 | Prepares and undoes | After `prepare`, `identify` reads the target. After the undo, it reads the original |
| L4 | Acts, observes, compensates | In a sandbox, `act`, `observe` and `compensate` leave no effect |

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Bridges are executables speaking JSON | Built into the binary per vendor | The kernel stays thin and vendor-free. Every company's lane and config centre differ |
| Only read values count | Accept declared values | Case row 8: everyone believed they were on the right environment |
| Identity is a vector bound to the task | One `env = staging` | A named environment says nothing about which commit each of ten services runs |
| Resolve before work starts | Find gaps when a check fails | Case rows 5 and 6: the gap that decided the task was known on day 2 and acted on day 17 |
| `observe` is a window with samples | Let agents add retries | A retry hides a real failure. A window states what was waited for and saw |
| Sandbox and real kept apart in every report | One pass is a pass | A sandbox that differs from production would otherwise close a real claim |
| Compensation holds the task | Clean up later | A real order left open costs money and trust |

### Failure modes

- **A bridge reads the wrong thing.** L1 asks that two instances read differently, but a bridge can still read a
  label instead of the running artifact. The marked probe for `route` and digests for `code` reduce this.
- **The sandbox lies.** Harness cannot fix a supplier sandbox that differs from production. It keeps the two
  records apart, and the real item stays open.
- **No exclusive hold.** A shared staging environment without lanes cannot be held. The record says "not held",
  and identity is read again after observing.
- **Too much fingerprint, or the wrong dimension missed.** Only the dimensions a spec names are read. A bug in an
  unread dimension is not caught, and the record does not claim it was.
- **Compensation fails.** The task stays open, with the effect named. A person decides.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| What a run was made on: read, declared, kept on the record | [evidence.rs](../../rust/src/evidence.rs) | `UnderTest`, `under_test`, `missing_under_test`, `run_recorded_on` |
| A task item that requires it, and the attestation that checks it | [tasks.rs](../../rust/src/tasks.rs) | `dod_add_on`, `prove_on`, `wanted_text` |
| A project item that reads before it runs | [tasks.rs](../../rust/src/tasks.rs) | `command_on` |
| A cited run checked against what an item wants | [claims.rs](../../rust/src/claims.rs) | `not_about` |
| Changing what an item must run on is a weakening | [contract.rs](../../rust/src/contract.rs) | `weakenings` |
| Finding environments the repository holds | [bootstrap.rs](../../rust/src/bootstrap.rs) | `find_environments`, `render_environments` |
| An existing bridge to an outside executable | [loopx.rs](../../rust/src/bridge/loopx.rs) | `executable`, `version`, `status_pull` |

### What is left

1. **The model and the protocol, version 1.** The dimensions, the spec constraints, the provider manifest and the
   eight operations. `under_test` grows into the fingerprint, with a provider and a time per fact. Done when
   today's `on` and `read` are rewritten as an equality constraint over a "local command" provider and every
   existing test and golden case passes unchanged.
2. **A conformance kit.** Levels L0 to L4 as runnable checks against any provider. Done when a deliberately
   broken provider fails at the level it breaks.
3. **Two reference bridges: local compose and a k8s lane.** Done when the OTA version vector is bound to a task's
   commits in a lane and a service at another commit stops the run. That reproduces row 8 of the case and
   catches it.
4. **Windows and compensation.** `observe` recorded with samples. `compensate` holds the task. Done when "not yet"
   and "failed" are counted apart, and a real action without a confirmed compensation keeps the task open.
5. **Matrix expansion and parties.** Done when the IM three-party, two-version spec yields one record per cell,
   and acquiring two of three devices releases both.
6. **Resolve-first and `needs_human`.** Done when a spec whose `identity.supplier` premise fails sends its ask
   within a minute of the task starting.
7. **The catalogue.** Providers registered once for the organization, through H1 and org packs.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Wrong-target passes | Passes whose fingerprint does not match the spec, over all passes | 0 |
| Gap found late | Days from task start to the first ask about an environment gap that decided the task | Under 1 day (case: 15 days) |
| Unread facts | Facts in a record that were declared, not read, for items with a spec | 0 |
| Waits told apart | Observations that timed out vs. failed, reported separately | Always both |
| Open effects | Real actions without confirmed compensation at task close | 0 |
| Provider levels | The level each provider's conformance run reached | Reported, never claimed |

### Cases

| Case | Expected |
|---|---|
| A query from a task in lane t42 reaches the default environment | The marked probe does not come back from t42. No run. Recorded as a route mismatch (case row 8) |
| One of ten services runs a commit other than the task's | `code` mismatch. No run |
| The supplier account lacks the benefit setting | `needs_human`. An ask to the supplier owner in the first minute. The item stays open (case row 5) |
| Only 16 hotels qualify, the premise asks 1 000 | The plan stops before running. The gap is named (case row 9) |
| A sandbox booking passes, the item asks `ext.supplier = "real"` | The item stays open. The report shows the sandbox pass apart |
| A real order is placed, cancellation is pending | The task cannot close. The pending effect is named |
| Search index refresh takes 90 s, window 300 s | Pass, with the samples. Not counted as a retry |
| IM: the oldest supported client fails, latest passes | The item fails, with one record per cell |
| IM: two of three devices acquired | Both released. No run |
| IM: push via sandbox, item asks production push | The item stays open |
| Negative: a value declared with `--on` where the spec asks a read | Not accepted for the spec. Holds today for project items |
| Negative: a provider whose `identify` returns a constant | Fails L1 |

### What was run

On 2026-12-25, nothing of the target was run: there is no provider, no protocol and no spec beyond `on` and
`read`. What exists was checked by `make verify` when PR #293 merged: a project item on board B reads the board
first and is not run on board A; a run on hardware A cannot attest an item that wants B; a value that cannot be
read or is given twice is refused. No lane, config centre, supplier sandbox, device farm or push channel has been
connected.

### What this cannot show

Whether real bridges can read the running artifact rather than a label, in a company's own mesh and config
centre. Whether the cost of resolving and identifying before every run is acceptable at the speed agents work.
Both need one real OTA team and one real IM team.

## Open questions

- Who writes the bridges: each team, or a platform team once for the organization? Proposed: the platform team,
  with the conformance kit as the contract.
- Should a spec be allowed to say "any lane" and let harness pick from `discover`? Proposed: yes, but the chosen
  instance goes on the record.
- How long may a fingerprint stay valid without reading again? Today a tree proven on B stays proven. For live
  data that is wrong. Proposed: per dimension, a `fresh_s` on the spec.
- Does the IM matrix get too big (client versions × OS × network profiles)? Proposed: pairwise cells by default,
  full product only on request.
