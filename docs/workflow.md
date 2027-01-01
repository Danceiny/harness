# Compose verification from a task goal

[简体中文](workflow.zh-CN.md)

A development agent needs two kinds of information. Domain playbooks describe how to reason about a result. Infrastructure plugins describe what this organization can observe and operate now. They are independently versioned. Neither supplies a list of workflows.

## Work from a goal and materials

An employee can ask the host agent to “put these alerts in order and tell me what is uncertain”. Use only files approved for this purpose. In a plain directory with no Git checkout, the agent can begin with

```sh
harness field start "Put these alerts in order" --material alerts.txt --material handover.txt
harness field show WORK
harness field submit WORK --result answer.json
```

Replace WORK with the returned id. Use UTF-8 text or JSON, at most 16 regular files, 64 KiB each and 256 KiB total. The prompt includes source text and enabled methods. Run it only in an approved host. Keep the answer outside shared directories. The host selects the steps and returns claims, citations and missing facts. For example, a source with the single line “Clock offset unknown.” supports this answer

```json
{"claims":[{"text":"Clock offset unknown.","evidence":[{"source":"S1","quote":"Clock offset unknown."}]}],"missing":["Obtain the offset from the recorder owner."],"workflow":[{"id":"read","goal":"Check the clock","needs":[],"reason":"Use the original record","claims":[0]},{"id":"order","goal":"Compare times","needs":["read"],"reason":"Ordering requires comparable clocks","missing":[0]}]}
```

The host names any selected active method in a step's optional method field. Each zero-based claim or missing index belongs to one step. A dependent cannot claim success after a blocked step. The CLI reopens the originals, checks digests and citations and marks interpretations for review. A checked quote alone cannot settle a policy decision. The record keeps local paths and citations, so retain the source files. Material work has no external actions. Leave any requested system change open until a trusted project bridge can verify it.

## Internal review and project binding

The local trust boundary is one OS account on one managed installation. Members are existing local engineer profiles, selected by the host. This does not authenticate mutually untrusted users sharing a filesystem. Isolate untrusted installations. Use an authorized human channel for membership, transfer, submission, review, binding and distribution. The agent can prepare a draft and preview it. The first human creates the organization and becomes its owner.

```sh
harness methods init studio
harness methods member sam --org studio --role desk --transfer
harness field start "Check the record" --org studio --material alerts.txt
harness field transfer WORK --org studio --goal "Check the record" --material S1
harness methods list
harness methods show DRAFT
harness methods submit DRAFT --org studio
harness methods show ITEM --org studio
harness methods approve ITEM --org studio --role desk --digest REVIEW
harness methods bind studio
```

Run the member steps as the actual member. Use the new work id and repeat --org on show and submit. A transfer creates fresh work from selected sources. Reassign the same role without --transfer to stop transfers, or use --remove to revoke membership. A reusable lesson in an answer becomes a private draft. To prepare one separately, use `harness methods suggest lesson.json` with the prompt's schema and two distinct synthetic examples. Inspect the contents and destination before submitting. Scrubbing direct copies and likely secrets cannot identify every sensitive paraphrase. A private draft can be discarded with `harness methods discard DRAFT --digest HASH`.

ITEM and REVIEW come from the submitted edition. The owner may reject it, or later disable an active method with its digest. Changing content requires another review. Bind from inside the trusted project. The binding is local to the member and checkout. Remove it with `harness methods bind -`. A pinned Git organization pack retains its installation and revision checks. It can only combine with the same organization. Ambiguous names stop planning. A role, a method and a previous result confer no action permissions.

## Public and directed editions

Create a separate, empty distribution directory. Prepare an outward-facing JSON edition with the approved name and version. Remove internal rules, customer data, thresholds, identifiers and actual examples. Public distribution uses a local directory or an independently mirrored snapshot. No hosted directory or network upload is required. Only mirror the distribution directory. Use the signing public key from a trusted source. For direct sharing specify --scope direct and --to with the recipient organization's public recipient key. The payload is sealed to that key.

```sh
harness methods publish ITEM --org studio --scope public --book outward.json --dir mirror
harness methods publish ITEM --org studio --scope public --book outward.json --dir mirror --digest PREVIEW
harness methods sync mirror --issuer PUBLICKEY
harness methods find "order alerts"
harness methods show EDITION
harness methods adopt EDITION --digest CANDIDATE --positive "Ordered two known offsets" --negative "Held one unknown offset"
harness methods withdraw RELEASE --org studio --dir mirror --digest PREVIEW
```

Use the exact preview digest and release id. Changes to the destination, audience or book invalidate that preview. Sync verifies the publisher and stores candidates. Select by goal locally. Inspect and try both cases on fresh examples before adoption. The two results are human observations. For organization intake add --org on the receiving commands and --role on adoption. Rejection leaves the active version alone. Disable the active edition before explicitly selecting another of the same name.

A withdrawal replaces that edition with a signed notice. Sync again to apply it. A bad neighboring record fails sync but verified withdrawals still take effect. Offline copies can keep operating until refreshed. Publication history reports a pending write after an interruption. Retry the same confirmed command. A directory alone cannot prove every recipient has stopped using a copy. Keep mirrors fresh and investigate unknown copies separately.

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

## Replay the same goals with simulated infrastructure

From the repository root on Unix, run the real CLI against disposable, read-only business records. Cargo needs the dependencies cached locally.

```sh
cargo test --manifest-path rust/Cargo.toml --locked --offline --test workflow_industries
```

| Goal | Evidence to compare | Counterexample |
| --- | --- | --- |
| [Verify a cancellation after a timeout](../rust/tests/support/org_reservation.rs) | Original tenant, account and reference, exactly one order, both statuses, settled fee and currency | An absent receipt cannot establish a zero fee. An unreliable lookup stops the plan at the journal. |
| [Identify missed notifications](../rust/tests/support/org_activity.rs) | Target audience, raw and distinct views, send decision and matching device receipt | A delayed receipt changes only its recipient. A send acknowledgement leaves delivery unknown. |
| [Verify an upgrade](../rust/tests/support/org_device.rs) | Work order, device identity, running release, later self-test and connectivity | A passing test from before the upgrade cannot certify it. |

To exercise another role, supply observations through a new test catalogue and change one source record between runs. The [test host](../rust/tests/workflow_industries.rs) submits a plan using the current prompt context and reads the saved result back in a separate process. Plans in these tests stand in for the host agent. They exercise execution and evidence checks without booking, sending or flashing anything. Live acceptance still requires the organization's own authorized bridge.
