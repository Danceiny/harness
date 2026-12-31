# Compose verification from a task goal

[简体中文](workflow.zh-CN.md)

A development agent needs two kinds of information. Domain playbooks describe how to reason about a result. Infrastructure plugins describe what this organization can observe and operate now. They are independently versioned. Neither supplies a list of workflows.

## Host loop

1. In a trusted project with an infrastructure manifest, start a task with its goal and acceptance criteria. Task creation and the brief point the host to `harness workflow prompt`. This reads the current catalogue. The resulting JSON includes the task, changed paths, available playbooks, capabilities, resources, the last attempt and a short history of previous capability choices.
2. Have the current agent select relevant playbooks and construct a graph for this goal. Send one JSON object to `harness workflow run` on standard input. Keep the plan outside the checkout. Writing a file into the checkout changes the context. The host can use `harness workflow run --planner /absolute/path/to/planner` to pass the prompt to a trusted local executable that returns JSON on stdout. No model or network service is selected automatically.
3. Read `harness workflow status`. A passed check has a sealed evidence record. Review the actual observations against the user's acceptance criteria. A successful predicate cannot establish more than its source measured. Fix prerequisites, refresh the prompt and plan again after a block.
4. Use `harness workflow resume` after interruption. Unchanged read-only plans rerun from fresh observations. An open ledger, a changed context or a plan containing an action prevents replay. Inspect outstanding effects with `harness testbed ledger`. Existing provider recovery still reconciles actions by reference.

For an uncertain target the planner can return `explore: true` without checks. The observed facts inform the next prompt. An external planner gets up to four rounds in one invocation. A failed final check stops the loop. A missing prerequisite can be reported directly using a plan with context, playbooks and a nonempty blocked reason. Only a verified run exits zero. A running, blocked or exploratory workflow holds the task. Set `workflow = true` under `[dod]` in .harness/project.toml to require a workflow even before the first run. Existing project gates and provider authorizations still apply.

## Plugin contracts

A playbook is a data-only TOML file. See the [embedded domain example](../rust/data/workflow/playbooks/embedded.toml). Built-ins cover online travel, messaging, feeds, enterprise applications and embedded systems. Install supplements under the engineer home's playbooks directory or .harness/playbooks in a project. Use a distinct name matching the filename. Ambiguous sources and unknown fields are rejected.

An infrastructure manifest lives under .harness/infra.

## Example

Here is a minimal shape for an organization with a lab provider.

```toml
schema = 1
name = "lab"
version = "1.0.0"
description = "Lab equipment inventory"
provider = "devices"
catalog = "tools/devices catalog"

[profiles.read]
run = "tools/devices observe"
env = { "route.region" = "east" }
```

A project may instead pin an installed manifest using only schema, installed (the name) and sha256 (a lowercase hex digest of the file in the engineer home's infra directory). Commands run in the checkout. Review these executables as project code. The catalogue must be read-only. The CLI limits time and output but does not sandbox the commands. Keep credentials in the adapter. Never send them in prompts, inputs, results or logs.

The catalogue emits one JSON object. Capabilities reference profiles in the trusted manifest. Live responses cannot introduce commands.

```json
{"resources":{"stations":["bay4"]},"capabilities":[
  {"id":"measure","profile":"read","description":"Read the queued count",
   "inputs":{"station":"Current station id"},"outputs":["count"],"requires":[]}
]}
```

One possible plan for a user asking whether a particular station drained is shown below. The host copies the current context token. It must choose an available resource or report a blocker.

```json
{"context":"<token>","playbooks":["embedded"],
 "steps":[{"id":"read","capability":"lab:measure","inputs":{"station":"bay4"}}],
 "checks":[{"fact":"read:count","covers":["D1"],"equals":"0","reason":"No messages remain queued"}]}
```

Declare dependencies using a step's needs array. Every required fact needs exactly one direct producer from the same infrastructure. The runner receives HARNESS_CAPABILITY, HARNESS_INPUTS and HARNESS_UPSTREAM as the local capability name and two JSON string maps, plus the [testbed observations](testbed-protocol.md). Its final line must be `HARNESS_RESULT={"count":"0"}` for this example, with every declared output and no others. A failed runner can end with `HARNESS_BLOCKED=` and a non-sensitive remedy. A profile may declare prepare, claim or act through the testbed protocol. Keep irreversible operations behind provider authorization and independent reconciliation. Never put a write in a read runner.

The runtime validates the graph before executing, serializes steps in dependency order and rechecks the environment around each observation. It binds evidence to the task goal, worktree, plan and step. Plans and observations stay in the task directory. Project experience retains capability names, playbooks and outcomes for future planning. See the [isolated CLI tests](../rust/tests/workflow.rs) for two organizations, two domains, changing inventory and unavailable capabilities.

Each check's covers array maps it to acceptance IDs in the task. Cover the whole set. A mismatched observation immediately stops downstream execution. Exploratory plans cannot claim or prepare resources. Actions require a recovery-enabled provider and have no direct planner inputs. Bind operation and recovery in the profile's act table using `{ from = "observed.key" }` for each. All bound keys must come from the declared upstream observations. The provider enforces its authorization and resource policy independently.
