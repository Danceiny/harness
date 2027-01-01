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

## One machine first

A new release can run on one machine first, and reach the others when that machine's human says so. The machines share a
git repository (→ [on another machine](concepts.md#on-another-machine)). On each machine that waits, the human writes in
`engineer.toml`:

```toml
[update]
after = "@ada"               # several with commas: all of them have to say so
```

The first machine changes nothing: it takes each release as described above. After some work with it:

```sh
harness self trial                   # this release against the one before, by the tasks closed with each
harness self vouch --from M-12       # let the others have it; the human's to say
harness self vouch --withdraw        # take that back
harness exchange sync                # hand either over
```

- **What is compared** comes from the [closure record](record.md): how often a task was stopped at the gate, corrected,
  sent back, finished by hand, stuck, asked for permission or had a check waived. It takes 3 closed tasks with each
  release. The tasks differ, so it shows what happened, not why, and gives no verdict. `vouch` needs one closed task.
- **A machine that waits** looks for the word at its hourly check and installs the newest release they all vouch for, never
  a newer one, with `harness self update` either. If it cannot read the repository, it stays on what it has.
- **The first machine is told who waits**, by `harness exchange sync` and `harness self trial`. `harness exchange list`
  shows which release runs where.
- **When the word is taken back**, a machine that has the release says so once, and in `harness doctor`. It does not go
  back by itself. `harness self rollback` on the first machine takes the word back too.
- **The word names a published release and nothing else.** Whoever can write to the repository can bring a release here
  earlier, but not another binary. A harness built from source cannot be vouched for: release it first.

This was tested on one Linux machine with separate homes, installations and a release server of its own, not yet with a
real release on real machines.

## Who is not updated

- **A harness up to 0.2.7.** It has no way to. Run the installer once more; from then on it takes care of itself. With
  the Claude Code plugin, a newer plugin does this for you, but Claude Code decides when a plugin is updated.
- **One that waits** for another machine's word (`[update] after`), until it is given.
- **One built from source** (`--source`, or a checkout). Background checks only announce a release. For a build copied by
  the installer, `harness self update` installs a newer verified release and switches to the release channel.
  Use `harness self rollback` to restore the source build. An in-place checkout stays under your control.
  If an older CLI just prints a source-build notice, rerun the [installer](../install.sh) with
  `--release --no-integrate --no-setup` once. A session in a checkout
  is also told, in its brief, when the `harness` on its `PATH` is older than that checkout (→ [the session brief](concepts.md#the-session-brief)).
- **CI** (`CI` is set), so a job does not change version halfway.
- **An installation you may not write to.** `harness doctor` says so.
