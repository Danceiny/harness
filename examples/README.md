# Examples

Files to copy from. Every TOML file here is loaded by the test suite, so it stays valid.

| File | What it shows |
|---|---|
| [`project-monorepo.toml`](project-monorepo.toml) | A project contract for a repository with a backend and a frontend: the testing ladder as Definition-of-Done items that apply only to the paths they cover, operations behind `harness x`, and project tripwires |
| [`engineer-backend.toml`](engineer-backend.toml) | A backend engineer: flagship for design and review, a fast tier for execution |
| [`engineer-sre.toml`](engineer-sre.toml) | A second engineer with a different role, stricter authorization and a longer evidence retention — two homes, two engineers |
| [`policy-strict.toml`](policy-strict.toml) | An authorization policy: money never automatic, publishing denied, a custom scenario with its tripwire, one exemption |
| [`notify-desktop.sh`](notify-desktop.sh) | A notify channel: desktop notification on macOS or Linux |
| [`notify-webhook.sh`](notify-webhook.sh) | A notify channel: post the event to a chat webhook |

## Using them

```sh
# a project contract
cp examples/project-monorepo.toml <your-repo>/.harness/project.toml    # then edit; `harness doctor` checks it

# a second engineer on this machine
export HARNESS_HOME=~/.harness-sre
harness setup --name "Grace" --role "SRE"
cp examples/engineer-sre.toml "$HARNESS_HOME/engineer.toml"            # then edit the id and name

# a notify channel: in engineer.toml
#   [notify]
#   command = "/path/to/harness/examples/notify-desktop.sh"
```
