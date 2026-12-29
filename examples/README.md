# Examples

[简体中文](README.zh-CN.md)

Files to copy from. Every TOML file here is loaded by the test suite, so it stays valid.

Model names in them are placeholders, not recommendations: `your-fast-model` stands for whatever the agent tool
you configure calls its fast model, and `opus` and `haiku` are Claude Code's own aliases. Put the names your tools
accept; `harness doctor` shows what each tier resolves to.

| File | What it shows |
|---|---|
| [`followup-local.cjs`](followup-local.cjs) | Local update delivery |
| [`followup-local.test.cjs`](followup-local.test.cjs) | Delivery regression tests |
| [`followup-host-opencode.py`](followup-host-opencode.py) | OpenCode delivery adapter |
| [`plan-adapter`](plan-adapter) | Local model adapter for writing and independently reviewing a task plan |
| [`architecture`](architecture) | Two architecture rules, one for layers and one for who writes a table, each with a sample that breaks it and one that keeps it |
| [`testbed-config-centre`](testbed-config-centre) | A bridge to a config centre in POSIX sh, speaking the testbed provider protocol: the template of [the bridge guide](../docs/bridge-guide.md), with a stand-in config centre; it reaches L3 |
| [`testbed-infra`](testbed-infra) | Read-only infrastructure snapshots and anonymized capability counts. See [the bridge guide](../docs/bridge-guide.md) for the offline L1 check. |
| [`incident`](incident) | A real incident of this repository, replayed: the records, the timeline, one refuted and one confirmed hypothesis |
| [`project-monorepo.toml`](project-monorepo.toml) | A project contract for a repository with a backend and a frontend: the testing ladder as Definition-of-Done items that apply only to the paths they cover, operations behind `harness x`, and project tripwires |
| [`engineer-backend.toml`](engineer-backend.toml) | A backend engineer: flagship for design and review, a fast tier for execution |
| [`engineer-sre.toml`](engineer-sre.toml) | A second engineer with a different role, stricter authorization and a longer evidence retention — two homes, two engineers |
| [`policy-strict.toml`](policy-strict.toml) | An authorization policy: money never automatic, publishing denied, a custom scenario with its tripwire, one exemption |
| [`policy-reinforcement.patch`](policy-reinforcement.patch) | A patch for an existing `policy.toml`: deploy script tripwire plus the `tweets` public-post match |
| [`notify-desktop.sh`](notify-desktop.sh) | A notify channel: desktop notification on macOS or Linux |
| [`notify-webhook.sh`](notify-webhook.sh) | A notify channel: post the event to a chat webhook |
| [`economics-round-sample.json`](economics-round-sample.json) | A round's raw usage events for `harness economics reconcile --offline`: a retry, a repeated event id, provider-billed actual cost, estimated cost and one unknown usage, across the 50/10/40 sessions |
| [`rsi-round.json`](rsi-round.json) | A round descriptor (`harness.rsi.round/v1`) for RSI source candidates: the grader, permission and budget paths a candidate may not change |
| [`rsi-compare-plan.json`](rsi-compare-plan.json) | A comparison plan (`harness.rsi.compare.plan/v1`) for `harness rsi compare`: one fixture task, an A/A pair of the baseline binary and a candidate binary, model, budget and timeout |

## Using them

```sh
# a project contract
cp examples/project-monorepo.toml <your-repo>/.harness/project.toml    # then edit; `harness doctor` checks it

# a second engineer under the same OS user: HARNESS_HOME must also be set where its agent tools start
export HARNESS_HOME=~/.harness-sre
harness setup --name "Grace" --role "SRE"
cp examples/engineer-sre.toml "$HARNESS_HOME/engineer.toml"            # then edit the id and name
claude                                                                 # this shell has HARNESS_HOME: Grace's session

# a notify channel: in engineer.toml
#   [notify]
#   command = "/path/to/harness/examples/notify-desktop.sh"
```
