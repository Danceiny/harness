# Testbed and bridge responsibilities

[简体中文](testbed-ownership.zh-CN.md)

Testbed decides whether a check can run and whether its evidence holds. A testbed bridge
implements the [provider protocol](testbed-protocol.md) for one system. Compose and Kubernetes
are built-in examples. The Rust bridge crate also connects to LoopX and OpenViking independently
of testbed. A crate name alone does not identify the owner of a decision.

| Decision or operation | Owner | Boundary |
| --- | --- | --- |
| Select requirements, expand matrix cells and route reads | Testbed | Pass the selected keys and cell to a provider. |
| Execute a local read | Local reader | Run the configured command and record its first line and provenance. |
| Translate provider operations | Compose, Kubernetes or a [custom provider](bridge-guide.md) | Report observed facts, versions, refusals and effects. Never decide whether the check passed. |
| Authorize changes and coordinate recovery | Harness policy and testbed orchestration | Check authorization before dispatch. Record effects and request compensation in reverse order. |
| Enforce claims, versions and actual changes | System of record | Reject stale writes and retain the state needed to undo changes across machines. |
| Judge evidence | Testbed | Compare observations to the specification and account for drift across the check. |
| Mirror tasks and read external progress | LoopX integration | The task layer owns links and completion criteria. The bridge handles CLI and version compatibility. LoopX owns its leases. |
| Index and retrieve context | OpenViking integration | Local memory files remain authoritative. The bridge handles HTTP transport and decoding. |

## One source per fact

For an item with a local command for `code.app` and a provider for `route.lane`, the provider
receives only `route.lane`. If every requested key is local, the provider is skipped.
If a key has neither a local command nor a provider, identification fails and names the missing
read. An unsuccessful local command never transfers ownership to the provider.

A provider can expand `code.*` into concrete keys. If it returns `code.app` while that key has a
local command, identification fails even when both values agree or the request contains only
the wildcard. This prevents two sources from silently competing for the same evidence.
Give the key one source by narrowing the provider's coverage or removing the local declaration.

The routing regression in [run.rs](../rust/src/testbed/run.rs) uses a disposable provider to
exercise mixed reads and overlapping wildcard results. It does not measure live service latency.

## Opt-in execution paths

For a provider whose reads can safely overlap, set `HARNESS_TESTBED_JOBS=4` to
resolve up to four matrix cells at once. The bound is per invocation. Values outside
1 through 8 select serial execution. Diagnostics retain cell order. This does not
parallelize preparation, checks with side effects, or compensation. Local read
commands in these cells must also be safe to run concurrently.

### Conditional identify

The legacy one-request provider remains the default. To try a provider that supports
the extension below, set both environment variables in the calling process.

* `HARNESS_TESTBED_VERIFY_PROVIDER` names the single compatible provider.
* `HARNESS_TESTBED_SCOPE` is a non-secret namespace identifying the system,
  tenant, credential identity and effective configuration generation. Change it
  whenever any of these changes. Do not enable reuse when that context is unknown.

The cache key also includes the current directory, manifest path and contents as
parsed, engineer, and request apart from its random ID. Only a successful identify
with explicit keys, complete versioned facts and no instance list, claim, human
request or effects is eligible. Providers must use versions covering the complete
observable state, including readiness and configuration. Never cache secrets.

A candidate causes a fresh identify request with an extra top-level field, for
example `"verify_versions":{"code.app":"42"}`. The provider must authorize the
current caller again and check every revision against the authoritative system.
Only the exact reply `{"ok":true,"verified":{"code.app":"42"}}` authorizes reuse.
Never copy revisions out of the request without checking. A mismatch, unavailable
validator, malformed response or ordinary v1 reply triggers a full read. Each
attempt has its own provider timeout. No result is used if that full read fails.
Original observation timestamps remain intact. Testbed evaluates the current rules.
Writes still use the existing conditional protocol and never go through the cache.

The first eligible write starts a local helper from the same binary. It holds up
to 64 records of 256 KiB each in memory behind a private Unix socket per user
and machine home. It serves up to 80 clients and exits after 30 seconds idle.
It never runs provider commands. Cache failures fall back to ordinary execution.
The operating-system account is the trust boundary. Namespaces prevent accidental
reuse, not access by other programs running under that account.

Unset both variables to bypass the helper immediately. Unset the jobs variable
to serialize reads again. No migration or installation is required. Check the
[cache lifecycle](../scripts/testbed-cache-test.py), [matrix](../scripts/testbed-matrix-bench.py)
and [CLI timing](../scripts/testbed-bench.py) with Python 3 and a path to the
built binary. Compare like builds under the same load. Keep these paths opt-in
where checking versions costs as much as reading the values.

## Shared read execution

For a stateless provider that can answer multiple JSON lines per connection, set
`HARNESS_TESTBED_POOL_PROVIDER` to its manifest name and `HARNESS_TESTBED_SCOPE`
to a non-secret identity, tenant and configuration generation. The socket is
`$HARNESS_HOME/tb-cache/providers/<name>.sock`. The providers directory must
belong to the current user with mode 0700. Each socket serves one configured
target. Give different targets distinct names. The provider must authorize each
read and return one JSON object per line. Do not select a target from the client
environment inside the helper. Request and response frames are limited to 256 KiB.

Only v1 identify reads with an actor, no token or write precondition and a 1–300
second deadline qualify. The broker ignores arbitrary command paths and never
forwards writes. Without an endpoint or opt-in, the ordinary command is used.
Once selected, the socket path takes priority over conditional caching. A failed
exchange fails the read without retrying through a second transport.

One helper per private machine home rotates between checkout queues. Up to eight
distinct reads can run, four per checkout, with 64 waiting callers. Identical
in-flight reads share one response. Identity includes the checkout, cwd, selected
manifest, actor, task, instance, scope, socket identity and all request fields
except the random ID. A later read checks again. Connections are exclusively
leased and bounded to 16 total. On checkout, idle connections older than 30 seconds,
closed peers and peers with unexpected pending data are discarded. Worker idle
shutdown releases the pool. Provider services have their own lifetime.

The [read-only Git example](../scripts/testbed-git-provider.py) takes one repository
path and serves code.head on githead.sock. Start it with an explicit private
HARNESS_HOME and a matching githead provider manifest. Stop it with Ctrl-C.
Unset HARNESS_TESTBED_POOL_PROVIDER before withdrawing the endpoint. The
[real checkout comparison](../scripts/testbed-live.py) takes a binary and a
repository. The [scheduler test](../scripts/testbed-scheduling-test.py) takes a
binary and deliberately delays reads to verify limits and namespace separation.
