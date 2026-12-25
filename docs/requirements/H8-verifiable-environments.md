# H8 · Verifiable environments for OTA and IM

[简体中文](H8-verifiable-environments.zh-CN.md)

| | |
|---|---|
| Status | **partial** |
| Release | 0.5 |
| Tracked by | [#316](https://github.com/Danceiny/harness/issues/316), [#236](https://github.com/Danceiny/harness/issues/236), [#189](https://github.com/Danceiny/harness/issues/189) |
| Read against | `ac33550` and the H8 completion branch, 2026-12-25 |

**A project check can now state what it must run on as constraints over eleven dimensions, have each fact read
by a command or by a provider speaking protocol version 1, refuse to run anywhere else, void a run during which
what it read moved, run once per cell of a matrix, watch a window, and keep a task open while an effect is not
undone. It can claim a party of devices all or none, prepare and act on its environment and undo it all after the
run, and a task reads what its checks need when it starts, so a gap only a person can close is asked about in the
first minute. Providers are registered once for the organization; the k8s lane bridge reaches L3 against a real API
server, and the compose bridge on a docker snapshot. It stays partial because what it checks is only as real as
each company's bridges: no config centre, device farm, supplier sandbox or push channel has been connected, and no
pod has rolled out under the k8s lane bridge, so an OTA booking or an IM delivery is not yet checked end to end.**
This page is the plan for those two kinds of product. Each difficulty has a row, each row has the part of the
environment that answers it, the system bridged for it, and how a pass proves it reached that target.

## Requirement and scope

A claim about an OTA site or an IM product is verified only where it can fail, against the object it is about,
and the record shows both. Harness does not build the environment. It states what each claim needs, asks a
bridge to provide and identify it, refuses to run where the identity does not match, and keeps what was
identified, observed and undone on the record.

The [benchmark case](../case-hotel-benefits.md) is an OTA task. Four of its rows are environment failures:

- row 5: the real cause was a setting on the supplier side, found only near the end;
- row 6: the one real check, a real order, stayed impossible while many synthetic ones ran;
- row 8: queries reached a default environment instead of the one under test, and deploys and services ended up
  somewhere other than intended;
- row 9: a data premise went unchecked until the feature it served had almost nothing to show.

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
- `harness lease add` holds a local process, path or container for a task, on this machine only: it says nothing to another developer's machine. `harness ask add` sends an early
  ask to whoever owns something. `harness x` runs declared operations under authorization.

### Why OTA and IM

The two are chosen because together they span the space, not because they are popular:

- **They fail in opposite directions.** OTA is a long chain of transactions whose truth sits with someone else:
  a supplier's inventory, a payment, an order that costs money. IM is a short path whose truth sits in many places
  at once: several devices, a push channel, the network at that moment. One is deep, the other is wide. A model
  that covers both is unlikely to miss a kind of environment that matters.
- **Together they hit all eleven dimensions hard.** OTA stresses `code`, `route`, `config`, `data`, `identity`
  and `ext` with real money. IM stresses `client`, `net`, `traffic` and `observe`, and `ext` again through push.
  Neither alone would; most other products sit between them (a payment app is OTA-like, a collaborative editor is
  IM-like, a game is IM plus scale).
- **One of them already happened here.** The [benchmark case](../case-hotel-benefits.md) is an OTA task that took weeks,
  and four of its rows are environment failures. Its numbers are the baseline for the measures below.
  IM is the counterweight: none of its difficulties (a client nobody can recall, a device that holds the state,
  a channel that only does its best) shows in the OTA case.
- **Both resist the usual escape.** Neither can be proven by a local container: the oracle is outside, the scale is
  only in production, and the decisive check can be irreversible. That is where an agent most often stops at a
  lower rung and calls it done, which is what harness exists to stop.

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
| O7 | Production data cannot be used, and masking removes the trait that triggers the bug | Case row 9 | A data premise states the trait (for example, a rate that carries the add-on under test), not the source. A data bridge must show the premise holds on what it prepared |

#### IM

| # | Difficulty | What answers it |
|---|---|---|
| I1 | One claim needs several parties present at once: two accounts, three devices, the server | A spec has named parties. Each party is a set of dimensions, claimed together or not at all |
| I2 | Client versions are not ours: store review, no recall, many old versions in the field. The server must hold for the oldest supported one | The `client` dimension takes a set (`oldest-supported`, `latest`). A spec expands into a matrix, one instance and one record per cell |
| I3 | Push is external and best effort: APNs, FCM, vendor channels, quotas, killed background processes | The `ext` dimension for the push channel. `observe` reads the delivery receipt within a deadline. Sandbox and production push are recorded apart |
| I4 | Real time and the network: reconnects, weak networks, ordering, duplicates. Bugs live in timing | The `net` dimension (latency, loss, a cut) prepared by a network bridge and read back. The profile is on the record |
| I5 | Scale exists only in production: a fan-out to 10 000 members, presence storms | The `traffic` dimension. A canary bridge prepares a share, observes metrics against a baseline over a window, and its `compensate` is the rollback |
| I6 | End-to-end encryption: the server cannot see content, so observation moves to the device | The `observe` dimension names the device log as the source. A server-side read cannot stand in for it |
| I7 | State lives on the device: database migrations, upgrade paths such as v1 straight to v3, history | A data premise on a device: a device prepared from a snapshot that carries the history, identified by the snapshot's digest |

#### Common to both

| # | Difficulty | What answers it |
|---|---|---|
| C1 | Shared environments are contaminated: several developers and agents, on different machines, deploy into the same lane or use the same account | Isolate first: a lane, colour tag and data prefix per task, so most things are not shared. Where something is shared, no lock: every fact carries the resource's own version, every write is conditional on it, and a run counts only if nothing it read changed. A lock on one machine would see none of the others |
| C2 | Identity is read, then the run starts: the object can change in between | Validate at the end: identify again after `observe` and compare versions. Any change voids the run, which is retried a bounded number of times and then reported with what changed it |
| C3 | The environment needed to prove a claim costs ten times the feature. In the case, the code had a first version almost at once and most of the time went to environments and waiting | Resolve the plan before work starts. A dimension that no provider satisfies is a gap, and its ask goes out in the first minute |

### The model

An environment is a value in eleven dimensions. A claim's spec constrains some of them. A provider satisfies
some of them.

| Dimension | Question | OTA | IM |
|---|---|---|---|
| `code` | Which artifacts run | Image digest of each of ten services | Server build, client build |
| `route` | Which instances a request reaches | Lane, colour tag, cluster, data centre | Gateway node, region |
| `config` | Flags, settings, experiment buckets | Config centre keys, A/B bucket | Rollout switches, protocol version |
| `data` | Which data, which premises, until when | Rates with the add-on under test, future stay dates | Accounts with history, a 10 000-member group |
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
| Instance | One resolved environment, with the versions it was read at | The engineer home, with the task |
| Plan | Isolate or claim, prepare, identify, run, act, observe, validate, compensate | The task record |
| Fingerprint | The value of each constrained dimension, each with the provider that read it and when | Sealed into the run's record |

`under_test` today is a fingerprint with one source (a shell command) and one constraint (equality).

### Specs: constraints, not only equality

```toml
[[dod.item]]
id = "book-with-addon"
run = "sh e2e/book_with_addon.sh"

[dod.item.env]
"code.*"        = { bound = "task" }            # every service runs this task's commit for its repository
"route.lane"    = { isolate = "task" }          # a lane of this task's own, shared with nobody
"data.rate_with_addon" = { at_least = 1, fresh_days = 1 }
"identity.supplier" = { claim = true, premise = "addon_enabled" }  # claimed in the pool, not locked here
"ext.supplier"  = { equals = "sandbox" }
"observe.order" = { within_s = 300, until = "addon present" }
```

| Constraint | Example | What it stops |
|---|---|---|
| Equals | `client.os = "iOS"` | What `on` does today |
| One of, or a range | `client.app` one of `oldest-supported`, `latest`; `fw >= 2.1` | Version ranges and compatibility matrices |
| Bound to the task | `code.*` bound to the task | The case's row 8: a service running another commit |
| Premise | `data.rate_with_addon >= 1`, fresh for a day | Checks running on data that cannot trigger the path |
| Mode | `ext.supplier = "sandbox"`, or `"real"` with a scenario | A sandbox pass presented as a real one |
| Window | observed within 300 s until a condition | Waiting for eventual consistency told apart from retrying a failure |

A spec with a set expands into a matrix. Every cell is its own instance and its own record, and the item passes
when every cell passes. The cache key is the tree plus the spec: a tree proven against the spec stays proven,
and a changed tree runs again, as project items with `on` do today.

### The bridge protocol

A provider is an executable. It reads one JSON request on stdin and writes one JSON response on stdout. The
protocol is versioned. This is how the LoopX bridge already works: the kernel stays one binary with no
runtime, and a bridge can be written in any language and shipped in an org pack. The normative contract a
company writes its bridges against is [the testbed provider protocol](../testbed-protocol.md).

| Operation | Does | Reversible | How harness treats it |
|---|---|---|---|
| `discover` | Lists instances: free lanes, idle devices, accounts | Read only | Called freely |
| `identify` | Reads the instance's value in each dimension asked | Read only | Goes into the fingerprint. Only read values count |
| `health` | Says whether the instance is usable now | Read only | Unusable is a reason, not a failed check |
| `claim`, `unclaim` | Marks a single-use resource (one physical device, one supplier account) as taken, in the resource's own system of record, by compare-and-set. Returns a fencing token and an expiry | Yes | Only where isolation is impossible. Recorded on the run, never a lock on this machine. A stale token is refused by the resource |
| `prepare` | Brings the instance to the spec: deploy branches, load data, set flags, install a build, shape the network | Usually | Each write carries the version it expects and fails with `conflict` if the resource moved. Each step registers its undo |
| `act` | Drives the business scenario: an order, a message | Maybe not | Authorized per scenario (H5). Registers its compensation |
| `observe` | Reads results over a window until a condition or the deadline | Read only | One record with every sample. Never a retry of a failure |
| `compensate` | Undoes what `act` did: cancel, refund, delete | Yes | The task cannot close until confirmed. It is recorded too |

```json
{"v": 1, "op": "identify", "provider": "lane", "instance": "lane-t42",
 "task": "T-…", "deadline_s": 60, "dimensions": ["code.search", "route.lane"]}
```

```json
{"ok": true,
 "facts": {"code.search": {"value": "sha256:…", "at": "2026-12-25T08:00:00Z", "version": "rv-88197"},
           "route.lane":  {"value": "t42",       "at": "2026-12-25T08:00:00Z", "version": "rv-88213"}},
 "claim": null, "effects": [], "needs_human": null}
```

- `needs_human` names an owner and what is missing, such as a supplier account without the add-on enabled.
  Harness turns it into an ask (A10) and leaves the item open. The agent does not route around it.
- Each operation declares its scenario in the provider's manifest. Harness does not guess from arguments, as
  with `[tools.x] scenario` today.
- A bridge that fails does not block work. It blocks evidence. No fingerprint, no pass. This keeps the
  existing fail-open decision.

### The two plans

#### OTA: a rate with an add-on can be booked

| Part of the environment | System bridged | Interface used | How a pass proves it reached the target |
|---|---|---|---|
| Ten services at the task's commits (O4) | Release platform, image registry, k8s | `prepare` deploys each branch into the task's lane. `identify` reads back each image digest | Each digest maps to the task's commit for that repository. One mismatch, no run |
| The lane and its routing (O4, C1) | Service mesh, colouring, registry | A lane per task: the colour tag is the task's. `identify` sends a marked probe | The probe's echo names the lane and every hop. The default environment cannot answer it |
| Flags and experiment buckets (O6) | Config centre, A/B platform | `prepare` sets, `identify` reads, undo restores | Values on the record. The test identity sits in the bucket asked for |
| Rates with the add-on, future dates (O2, O7) | Test data factory, database branch or snapshot | `prepare` loads. `identify` counts the premise | Premise count of at least 1 and not expired, before the check runs |
| Supplier test account (O1) | Account pool, `harness secret` | `claim` in the pool by compare-and-set. `identify` reads account settings. A wrong setting returns `needs_human` | The setting is on the record. A wrong one is an ask in the first minute, not weeks later |
| Supplier in sandbox, then real (O1, O3) | Supplier sandbox or replay, the real supplier | Sandbox: `act`, `observe`. Real: `act` after approval, with `compensate` = cancel | Sandbox and real records are kept apart. The real item closes only with a real order and its confirmed cancellation |
| The order shows the add-on (O5) | Order service, logs | `observe` within 300 s | Every sample on the record. A timeout fails with the samples, not a silent retry |

#### IM: a message to a large group reaches old and new clients, and read state syncs

| Part of the environment | System bridged | Interface used | How a pass proves it reached the target |
|---|---|---|---|
| Three parties: sender, receiver, the receiver's second device (I1) | Device farm, emulator pool | `claim` all three in the farm's reservation system, or unclaim any taken. `prepare` installs builds | Each device's build number and OS read back |
| Oldest supported and latest client (I2) | Internal distribution, store builds | Matrix: one instance per cell | One record per cell. The item passes when all pass |
| Accounts, one in a 10 000-member group (I1, I7) | Account pool, data factory, device snapshots | Accounts created per task where possible, `claim` otherwise. `prepare` from a snapshot with history | Group membership and the snapshot digest on the record |
| Weak network on the receiver (I4) | toxiproxy, `tc`, the farm's network shaping | `prepare` a profile. `identify` reads it back | The profile in effect, read during the run |
| Push via APNs sandbox (I3) | Push test channel, vendor channels | `observe` the delivery receipt | Receipt id and time. Sandbox and production push never mixed |
| Delivered and read on device (I6) | Device log collection | `observe` within a deadline | Events read from the device, not from the server |
| Fan-out at scale (I5) | Load platform, canary platform | `prepare` a share. `observe` metrics against a baseline. `compensate` = rollback | The window, the samples and the baseline on the record. Rollback recorded if taken |

### Bridges to build, by kind

| Kind | Typical systems | Dimensions | Main operations |
|---|---|---|---|
| Artifacts and deploys | Image registry, k8s, release platform | `code` | identify, prepare |
| Topology | Mesh lanes, colouring, service registry | `route` | prepare (a lane per task), identify |
| Configuration | Config centre, flags, A/B platform | `config` | prepare, identify |
| Data | Test data factory, database branches, snapshots | `data` | prepare, identify |
| Identity | Account pool, `harness secret` | `identity` | claim, unclaim |
| External sandboxes | Supplier, payment, push, SMS | `ext` | identify, act, observe, compensate |
| Clients | Device farm, emulators, browser grid, internal distribution | `client` | claim, prepare |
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
| L2 | Is safe when shared | A write with a stale version is refused. Of two concurrent claims, one wins. A stale fencing token is refused. An expired claim frees itself in the shared system |
| L3 | Prepares and undoes | After `prepare`, `identify` reads the target. After the undo, it reads the original |
| L4 | Acts, observes, compensates | In a sandbox, `act`, `observe` and `compensate` leave no effect |

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Bridges are executables speaking JSON | Built into the binary per vendor | The kernel stays thin and vendor-free. Every company's lane and config centre differ |
| Only read values count | Accept declared values | Case row 8: everyone believed they were on the right environment |
| Identity is a vector bound to the task | One `env = staging` | A named environment says nothing about which commit each of ten services runs |
| Resolve before work starts | Find gaps when a check fails | Case rows 5 and 6: the gap that decided the task was known early and acted on weeks later |
| `observe` is a window with samples | Let agents add retries | A retry hides a real failure. A window states what was waited for and saw |
| Sandbox and real kept apart in every report | One pass is a pass | A sandbox that differs from production would otherwise close a real claim |
| Compensation holds the task | Clean up later | A real order left open costs money and trust |
| Isolate first, then optimistic validation, with any claim in the resource's own system | A lock or lease on the developer's machine | Several developers and agents share one staging from different machines; a local lock sees none of them. A central lock server is one more thing to run and to fail. Versions and conditional writes already exist in the systems bridged (k8s `resourceVersion`, etcd, config centres, Git refs) |

### Failure modes

- **A bridge reads the wrong thing.** L1 asks that two instances read differently, but a bridge can still read a
  label instead of the running artifact. The marked probe for `route` and digests for `code` reduce this.
- **The sandbox lies.** Harness cannot fix a supplier sandbox that differs from production. It keeps the two
  records apart, and the real item stays open.
- **No versions.** A system that offers no version or conditional write cannot be validated optimistically. Its
  facts are recorded as unversioned, and the run says a concurrent change could not be ruled out.
- **Contention.** Under heavy sharing, validation keeps failing. Retries are bounded; then the run is reported
  with what changed and by whom, if the system says, and the answer is to isolate, not to lock.
- **Too much fingerprint, or the wrong dimension missed.** Only the dimensions a spec names are read. A bug in an
  unread dimension is not caught, and the record does not claim it was.
- **Compensation fails.** The task stays open, with the effect named. A person decides.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| What a run was made on: read, declared, kept on the record | [evidence.rs](../../rust/src/evidence.rs) | `UnderTest`, `under_test`, `missing_under_test`, `run_recorded_on`, `run_recorded_testbed` |
| A task item that requires it, and the attestation that checks it | [tasks.rs](../../rust/src/tasks.rs) | `dod_add_on`, `prove_on`, `wanted_text` |
| A project item that reads before it runs, by `on` and `read` or by a spec: one path | [tasks.rs](../../rust/src/tasks.rs) | `command_env` |
| Dimensions, facts with provider, time and version, the fingerprint, the sealed record | [testbed/mod.rs](../../rust/src/testbed/mod.rs) | `DIMENSIONS`, `Fact`, `Fingerprint`, `Record`, `under_test_of` |
| Specs: eight constraint kinds, the matrix, the check | [testbed/spec.rs](../../rust/src/testbed/spec.rs) | `Constraint`, `parse`, `expand`, `check`, `describe` |
| The protocol, version 1, its codes, schemas and response rules ([spec](../testbed-protocol.md)) | [testbed/protocol.rs](../../rust/src/testbed/protocol.rs) | `Op`, `Request`, `Response`, `Claim`, `Effect`, `NeedsHuman`, `CODES`, `SCHEMAS`, `violations` |
| Manifests, the catalogue of the repository, the engineer and the organization, calling a provider, the local provider, the conformance kit with the protocol rules | [testbed/provider.rs](../../rust/src/testbed/provider.rs) | `Manifest`, `catalogue`, `hold`, `call`, `identify_local`, `conform`, `protocol_rules` |
| Where the organization registers its providers once | [catalogue.rs](../../rust/src/catalogue.rs) | `organization_providers` |
| Optimistic validation and windows | [testbed/validate.rs](../../rust/src/testbed/validate.rs) | `compare`, `Validation`, `observe`, `Window` |
| The task's ledger of claims and effects | [testbed/ledger.rs](../../rust/src/testbed/ledger.rs) | `Ledger`, `holds_task` |
| Reading a fingerprint from commands and a provider; binding code to the task | [testbed/run.rs](../../rust/src/testbed/run.rs) | `identify`, `binding`, `mismatch_text` |
| What a check does around its run: a party claimed all or none, changes prepared, one real action, all undone after | [testbed/stage.rs](../../rust/src/testbed/stage.rs) | `Plan`, `claim_party`, `release`, `prepare`, `act`, `compensate` |
| Every operation of a check authorized at once, without asking at the keyboard | [commands/gates.rs](../../rust/src/commands/gates.rs) | `authorized_quietly` |
| Resolve first: what each check needs, read when the task starts, asks drafted | [testbed/resolve.rs](../../rust/src/testbed/resolve.rs), [commands/work.rs](../../rust/src/commands/work.rs) | `resolve`, `draft_ask`, `cmd_task_new` |
| `harness testbed`: list, identify, resolve, conform, claim a party, act, compensate under authorization | [commands/testbed.rs](../../rust/src/commands/testbed.rs) | `cmd_resolve`, `cmd_conform`, `cmd_claim`, `cmd_act`, `cmd_compensate`, `authorized` |
| A cited run checked against what an item wants | [claims.rs](../../rust/src/claims.rs) | `not_about` |
| Changing what an item must run on, how it is read, or what it claims, prepares or does, is a weakening | [contract.rs](../../rust/src/contract.rs) | `weakenings` |
| Finding environments the repository holds | [bootstrap.rs](../../rust/src/bootstrap.rs) | `find_environments`, `render_environments` |
| The k8s lane bridge: lanes as namespaces, services as Deployments, writes as JSON Patches that test `resourceVersion`, a cluster snapshot | [k8s_lane.rs](../../rust/crates/harness-bridge/src/k8s_lane.rs) | `serve`, `Kube`, `Kubectl`, `Snapshot` |
| The compose bridge: instances as compose projects, facts versioned by container id and start time, writes as override files under a lock directory, claims in a file with fencing tokens, a docker snapshot | [compose.rs](../../rust/crates/harness-bridge/src/compose.rs) | `serve`, `Compose`, `DockerCli`, `Snapshot` |
| A built-in bridge run as a provider; a manifest command with arguments | [commands/testbed.rs](../../rust/src/commands/testbed.rs), [testbed/provider.rs](../../rust/src/testbed/provider.rs) | `cmd_serve`, `program_of` |
| An existing bridge to an outside executable | [loopx.rs](../../rust/src/bridge/loopx.rs) | `executable`, `version`, `status_pull` |

### What is left

The six items of the first version are done: one path for `on` and `read` (`command_on` is gone, its tests
unchanged), the compose bridge and the k8s lane bridge against a real API server, parties claimed all or none,
checks that claim, prepare and act and undo it all after the run, resolving when the task starts, and providers
registered once for the organization. What is left needs infrastructure and teams this repository does not have:

1. **A cluster with nodes, and a docker daemon.** The k8s lane bridge has run against an API server with no
   kubelet, so no pod has rolled out under it; the compose bridge has run on a docker snapshot only. Done when
   `harness testbed conform` reaches L3 on a lane whose pods roll out (with `k8s-real.sh` pointed at a kind
   cluster, or a company's own), and on a laptop's docker.
2. **The company bridges.** Config centre, device farm, supplier sandbox and push channel are each company's own:
   the [bridge guide](../bridge-guide.md) and its template are where they start. Done when one OTA team books
   through a supplier sandbox and one IM team delivers to a claimed party of devices, each as a project check
   that passes only on the environment it names.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Wrong-target passes | Passes whose fingerprint does not match the spec, over all passes | 0 |
| Gap found late | Days from task start to the first ask about an environment gap that decided the task | Under 1 day (case: more than two weeks) |
| Unread facts | Facts in a record that were declared, not read, for items with a spec | 0 |
| Waits told apart | Observations that timed out vs. failed, reported separately | Always both |
| Open effects | Real actions without confirmed compensation at task close | 0 |
| Provider levels | The level each provider's conformance run reached | Reported, never claimed |

### Cases

| Case | Expected |
|---|---|
| A query from a task in lane t42 reaches the default environment | The marked probe does not come back from t42. No run. Recorded as a route mismatch (case row 8) |
| One of ten services runs a commit other than the task's | `code` mismatch. No run |
| The supplier account lacks the add-on setting | `needs_human`. An ask to the supplier owner in the first minute. The item stays open (case row 5) |
| Far fewer items qualify than the premise asks | The plan stops before running. The gap is named (case row 9) |
| A sandbox booking passes, the item asks `ext.supplier = "real"` | The item stays open. The report shows the sandbox pass apart |
| A real order is placed, cancellation is pending | The task cannot close. The pending effect is named |
| Search index refresh takes 90 s, window 300 s | Pass, with the samples. Not counted as a retry |
| IM: the oldest supported client fails, latest passes | The item fails, with one record per cell |
| IM: two of three devices claimed | Both unclaimed. No run |
| Two developers on different machines prepare the same shared flag | One write wins; the other gets `conflict`, reads again and either proceeds or reports |
| A flag changes during a run | Validation after `observe` sees the new version. The run is void |
| IM: push via sandbox, item asks production push | The item stays open |
| Negative: a value declared with `--on` where the spec asks a read | Not accepted for the spec. Holds today for project items |
| Negative: a provider whose `identify` returns a constant | Fails L1 |

### What was run

On 2026-12-25, `make verify` passed with every Rust test (1534, after merging main) on this branch. Against local commands and the
fake provider in `rust/tests/fixtures/testbed`, it shows that:

- an item whose supplier reads `real` where the spec wants `sandbox` is not run, and one below an `at_least`
  premise is not run;
- a passing run keeps its spec, fingerprint and validation sealed, and is cached on an unchanged tree;
- a run that changes what it read is void, and one whose provider version moved is void;
- a `one_of` spec runs per cell and names the cell that failed;
- a window observed through the provider is recorded with its samples;
- a task with an open effect in its ledger cannot close, and a corrupt ledger fails rather than passes;
- the fake provider reaches L4, and each deliberately broken variant stops at the level it breaks;
- through the real binary and the k8s lane bridge, on a cluster snapshot: a check bound to the task passes when
  the task's lane runs its commit, is not run once the task commits again, and fails on a lane owned by another
  task; the bridge reaches L3 and leaves the snapshot as it found it. Its own tests show a write at a moved
  `resourceVersion` refused as a conflict, one claim winning with a token that only grows, and an undo over
  someone else's change refused.
- through the real binary and the compose bridge, on a docker snapshot: a check bound to the task passes when the
  task's compose project runs its commit, is not run once the task commits again, and fails on a project owned by
  another task; the bridge reaches L3 and leaves the snapshot as it found it, and a daemon that does not answer is
  reported. Its own tests show a stopped service read as not running, a write at a moved container version refused
  as a conflict, exactly one of eight concurrent claims winning with a token that only grows, compensate idempotent
  and done from another process, an undo over someone else's change refused, and protocol 2 refused.

Added after the first version, run against the same fake provider and local commands only:

- `on` and `read` take the spec's path: the tests of #236 pass unchanged, and a run on hardware A of an item that
  wants B is not run, with how A was read;
- through the real binary and the fake provider: a check that claims three devices while another task holds one
  is not run and holds nothing; once all three are free it runs and gives all three back. A check that prepares
  and acts waits for authorization of all three operations at once, then, after a run that fails, undoes both
  and puts the value back; the next run asks again, since a yes is spent by the run it allowed;
- `harness task new` reads what each check needs before any work: ready, a value that does not match with how it
  was read, and `needs_human` from the provider, for which an ask is drafted once;
- the organization's providers are found through `[org] tools` or `[org] providers`, and a repository's manifest
  of the same name runs its own command under the organization's scenario;
- changing an item's `claim`, `prepare` or `act` is a weakening of the contract.

On 2026-12-25 the k8s lane bridge ran through `kubectl` against a real API server: kube-apiserver,
kube-controller-manager (deployment and replicaset controllers) and kubectl v1.38.0, etcd v3.7.5, started on one
machine by [k8s-real.sh](../../rust/tests/fixtures/testbed/k8s-real.sh). `harness testbed conform` reached L3 on
lanes seeded there, and left them as it found them but for the fence annotation, which only grows. That server
refused what the snapshot had let through, and the bridge was fixed for each: a claim on a resource whose name
cannot be in an annotation key (`device/1`), and a task id longer than the 63 characters of a label value, as a
forked task's is, which failed even to identify. Four writers racing one `if_version`: one won, three got
`conflict`. With the controller manager paused, `identify` read `(rolling out: …)` until it ran again. There is
no kubelet and no scheduler, so no pod ran: its Deployments have `replicas: 0`, and the rollouts that completed
had nothing to start. Conformance's target is written in the pod template's annotation there; written in an
image tag on a cluster with nodes, it names an image that does not exist, and the rollout stays incomplete.

No real cluster with nodes, config centre, supplier sandbox, device farm or push channel has been connected. No
docker daemon was reached either: the compose bridge calls `docker`, which was not run here.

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
