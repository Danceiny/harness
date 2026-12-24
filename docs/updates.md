# Updates

[简体中文](updates.zh-CN.md)

Using harness is enough to stay on the latest stable release. There is nothing to run and nothing to answer.

## What happens

1. Any `harness` command or hook of an installed release starts a check, at most once an hour, and goes on
   without waiting for it.
2. The check asks GitHub which release is the latest. Drafts and prereleases are never taken.
3. It downloads that release, compares it with the checksum published beside it, and runs it once.
4. Only then does it replace the installed binary, in one step. A command that runs meanwhile gets the old
   version or the new one. Work in progress is not touched.
5. The new version refreshes the hooks, contract and skill it finds already wired for you. It wires no tool that
   was not. Files in a repository are left alone.
6. Your next session says what changed: first what may affect you, then up to three new things. Claude Code
   shows it to you; other agents are asked to pass it on. In your own terminal it follows the next command.

If any step fails, the version you have stays, and the check is tried again within the next hour of use.
`harness doctor` names the failure.

## Read more, go back, stop it

| You want to | Do this |
|---|---|
| read all that changed | `harness self changes` |
| go back | `harness self rollback`: that version is not installed again by itself; the next release is |
| update now | `harness self update` |
| stop updates | `[update] auto = false` in `engineer.toml`, or `HARNESS_UPDATE=off` in the environment |

## Who is not updated

- **A harness up to 0.2.7.** It has no way to. Run the installer once more; from then on it takes care of itself. With
  the Claude Code plugin, a newer plugin does this for you, but Claude Code decides when a plugin is updated.
- **One built from source** (`--source`, or a checkout). It says once that a release is out.
- **CI** (`CI` is set), so a job does not change version halfway.
- **An installation you may not write to.** `harness doctor` says so.
