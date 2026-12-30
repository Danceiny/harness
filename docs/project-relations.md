# Project relations

[简体中文](project-relations.zh-CN.md)

A relation points from a consumer to a provider. Each engineer keeps a local view. If the order page reads `cancelFee`, the front-end project records that observation. The back-end agent can then trace consumers before removing the field.

## Start in the consumer checkout

```sh
harness relation projects
harness relation scan
harness relation record --kind api --component orders --target git:example.test/orders/back --resource cancelFee --version 2 --environment test --confidence observed --evidence src/orders.ts:31 --detail 'Fee is required by the order page'
harness relation list --query cancelFee
```

Use the exact identity printed in the target checkout. The host, repository namespace and nested project directory distinguish projects. Worktrees of one origin share an identity. A local-only or package reference is a lead. A checkout, access grant and receiving node are separate decisions.

Initialization reads dependency declarations and the local task index. Checkpoints also pick up references in the current task, handoff and bounded changes. They do not invoke a model. The working agent records what the evidence means. Use `api` or `depends` for directional dependencies, `owns` for components, `uses` for tools, `history` for past work and `related` for context. Use `other` with a description for a new meaning. Confidence is `inferred` by default. Use `observed` or `confirmed` only with supporting evidence. A high confidence alone cannot dispatch work.

Repeat a record with the same source and scope to correct a description. Other versions, environments and independent sources coexist. `harness relation show --id L-example` reads a permitted observation. `harness relation withdraw --id L-example` retires a local finding. An empty result can mean incomplete coverage.

## Share a permitted conclusion

A person grants access at each end of an existing team with an explicit common organization. For example, on the front-end machine and then on the back-end machine, respectively:

```sh
harness relation access --target git:example.test/orders/front --member back --mode all
harness relation route --target git:example.test/orders/front --member front --epoch 1
```

```sh
harness relation access --target git:example.test/orders/front --member front --mode all
harness relation route --target git:example.test/orders/front --member front --epoch 1
```

Each grant replaces the previous mode for that peer and project. Prefer the narrowest mode: `share` sends, `view` receives, `both` exchanges observations, `work` allows collaboration alone, `all` includes both directions and collaboration, and `off` revokes access. Only tag a record with `--share` if its endpoints, scope and description may be disclosed. Keep private text in the source project. The transport omits the local evidence and task reference. Recipients cannot redistribute received observations through this mechanism.

The team listener exchanges authorized views directly. Use `harness relation sync` to refresh or retry. The hub does not store a relation index. A disconnected recipient can still have an older view until its grant or snapshot expires. A new member needs an available authorized source. Fresh snapshots replace the previous view from that source, including withdrawals.

## Check an impact

In the provider task, run `harness relation trace --resource cancelFee --version 2 --environment test`. For a probable risk, ask the consumer to check a specific step.

```sh
harness relation assess --id L-example --outcome check --version 2 --environment test --step remove-fee --goal 'Check parsing without cancelFee'
harness relation waits --task T-example
```

Use actual observation and task IDs from the output. A question creates no repair task. The receiver lists requests with `harness relation waits`, then uses `harness relation reply --id REQUEST --verdict clear --version 2 --environment test --result "parser verified"` after checking compatibility. `unknown` and `affected` keep the step waiting. A matching `clear` or a repair's `fixed` response releases that dependency for local verification. A withdrawn request cannot release a step. To replace it, submit a fresh request of the same kind for the same goal and scope. Repeating a different request on that step cannot replace it. A changed checkout revision or withdrawn observation requires reassessment.

For a direct conclusion, bind an actual check to the current task, observation, revision printed by trace, version, environment and outcome. For example, substitute the real identifiers and the project's compatibility test below. The test must establish the stated outcome, including for a test that reproduces a failure.

```sh
harness prove --on relation=L-example --on revision=REV --on version=2 --on environment=test --on outcome=contract -- ./check-parser-conflict
harness relation assess --id L-example --version 2 --environment test --outcome contract --evidence E-example --step remove-fee --goal 'Accept orders without cancelFee'
```

`clear` ends a path. `propagate` continues the investigation. Use `contract` for an established incompatibility or `runtime` for an observed failure. Either submits a repair to the designated receiver. Use one request per independently testable result. Match project, component, resource, consumer version, environment and goal. Reuse the same goal wording across sources. A lost receipt must lead back to the reserved task number. The `accepted` receipt carries the shared dispatch ID. It does not release a waiting step. Each source still needs its own acceptance. A new request after the receiving task ends opens a new round.

When the receiver is offline, keep working on independent steps. Freeze a receiver with `harness relation route --target git:example.test/orders/front --member freeze --epoch 1` before a handoff. An unreachable old node does not authorize a replacement.

Automatic contract hints cover selected syntax in bounded diffs of tracked files. Check untracked or large changes manually. Sharing uses direct per-project snapshots of at most 8 MiB. An offline copy can remain readable until expiry, at most one day.

## Move the receiving node

After freezing, use the same route command with `--member export:bob --epoch 2` to seal the intake record for the successor. Transfer the tasks separately through an authorized handoff, preserving task and dispatch IDs. The new node must already point to the old member. Import with `--member import:front --epoch 2 --file PATH`, then activate with `--member bob --epoch 2`. Update callers to that receiver and epoch. An exported node cannot resume intake.
