# A6 · Work leaves the machine it was made on

[简体中文](A6-workspace-sync.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.1; task bundles in 0.2.1 |
| Tracked by | [#235](https://github.com/Danceiny/harness/issues/235), [#268](https://github.com/Danceiny/harness/issues/268) |
| Read against | `0491cb0`, 2026-12-24 |

**Code and documents must be committed and pushed before a task closes; the task record moves only when someone
exports it.** The first half is a gate. The second is a decision: task records never enter a repository, so there is
no background sync. One gap remains: a bundle silently leaves out evidence that only the handoff names. The export
now lists what it carries, refuses on common sensitive content and leaves raw logs behind unless asked.

## Requirement and scope

Another machine can continue the work: it has the code, the shared documents and, when the task moves, its record.

Out of scope: how current the handoff is (A5), the form of its references (A7), and a mirror of evidence off the
machine (H2, [#181](https://github.com/Danceiny/harness/issues/181)).

## Design

### How it works today

- Every repository the task changed gets two items. `committed` fails while Git shows changed or untracked files;
  harness's own state directories are left out. `pushed` fails while no remote-tracking branch contains HEAD.
- With no remote, `pushed` is shown as SKIP and does not hold the task. A project may switch an item off in its
  contract.
- `.harness/local/` is ignored by Git. Task records and handoffs live in the engineer's home.
- `harness sync` moves nothing. It says where the records are and names the two commands that move a task.
- `harness task export` writes one JSON file: task, handoff, asks, and each evidence record the task record names, with
  a SHA-256 per file. It lists every file it would carry with its size and whether it travels; raw logs are not
  carried unless `--with-logs` is given (each record still carries its command, exit code, commit and the log's
  SHA-256 and size); common sensitive content refuses the export, naming where it is and never the value, and a
  person may allow each finding by id (`--allow-sensitive`), recorded in the bundle. `harness task import` checks
  everything before it writes, points the task at the local clone, marks a record without its log omitted, not
  verified, and refuses to overwrite.

### Target

What must stay true:

1. A task with changes in several repositories needs every one of them committed and pushed.
2. Import writes all or nothing.
3. A bundle says what it carries as clearly as what it leaves out.

New: before writing, the export lists the files it will carry (with sizes) and refuses on likely secrets or personal
data ([#235](https://github.com/Danceiny/harness/issues/235)). It also reads the handoff for evidence ids and either
carries those records or names them as missing ([#268](https://github.com/Danceiny/harness/issues/268)).

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Records stay in the engineer's home | Commit them to the repository | Decided by the owner on 2026-12-21. A record holds messages and grants that a repository's readers should not see |
| An explicit bundle | Sync homes in the background | Moving a task is rare, and sending data off a machine should be somebody's act |
| Ask Git's local view | Contact the remote at every stop | A stop must be fast and work offline |

### Failure modes

- **The remote branch was deleted.** HEAD is still in the local remote-tracking branch, so `pushed` passes. Only a fetch
  would show it.
- **A repository with no remote.** The work can close and exist on one disk. The SKIP line is the only sign.
- **The machine is lost.** Pushed code survives. Task records that nobody exported do not.
- **Two people import one bundle.** Both hold a copy and nothing merges them. The task id is the same, the
  histories part.

## Implementation

### What exists

| Part | File | Symbols |
|---|---|---|
| Items per repository | [tasks.rs](../../rust/src/tasks.rs) | `committed_result`, `BUILTIN_ITEMS`, `how_to_push` |
| What Git says | [util.rs](../../rust/src/util.rs) | `git_is_pushed`, `git_has_remote`, `git_status` |
| Bundle | [bundle.rs](../../rust/src/bundle.rs) | `export`, `import`, `NOT_CARRIED`, `referenced_evidence`, `prepare_export`, `ExportOptions` |
| Sensitive content check | [sensitive.rs](../../rust/src/sensitive.rs) | `Finding`, `scan_text`, `scan_value` |
| Commands | [work.rs](../../rust/src/commands/work.rs) | `cmd_sync`, `nothing to` |

### What is left

1. Evidence named only in the handoff ([#268](https://github.com/Danceiny/harness/issues/268)). Done when such an id is carried, or listed as not carried with a
   reason, and an import repeats that notice.

## Evaluation

### Measures

| Measure | How it is counted | Target (proposed) |
|---|---|---|
| Closed but not pushed | Closed tasks whose final commit is on no remote, over closed tasks in repositories with a remote | 0 |
| Resumable elsewhere | Imports after which the handoff check passes and the open items are the same, over imports | 100% on fixtures |
| Evidence lost in a move | Evidence ids in the record or handoff that the receiver cannot open and was not told about | 0 |
| Leaks | Planted secrets found in decoded bundles, over planted secrets | 0 for the listed types |

### Cases

| Case | Expected |
|---|---|
| One changed file and one untracked file | `committed` fails and names both |
| Committed, not pushed | `pushed` fails and says how to push |
| No remote | `pushed` is SKIP, the other items still count |
| Import into a clone at another path | The task points at the new clone; the handoff check passes |
| Import the same bundle again | Refused, nothing changed |
| Handoff names evidence the record does not | Notice at export; today it is dropped without a word |
| A log with a fake phone number, ID number or key | Export refused (exit 1), the finding named by kind, place and id, never the value; a person may allow it by id |
| The same value base64-encoded in a log | Decoded and refused; the place says `(base64)` |
| Export with no `--with-logs`, then import | The record keeps command, exit code, commit and the log's SHA-256 and size; `evidence show` says raw output not carried; not verified |

### What was run

On 2026-12-24, at `0491cb0` on Linux: the 15 tests selected by `bundle::` passed, and so did
`uncommitted_work_and_unpushed_commits_are_not_done`. All six cases were tried with the real binary in scratch
repositories. The first five behaved as the table says. In the last one the export reported 0 evidence records while
the handoff inside the bundle still named the run.

On 2026-12-25, at this branch on macOS: the 20 tests of `bundle::`, the 5 of `sensitive::`, and the export/import
tests of `commands::work` pass, with a real binary in a scratch home. `harness task export` on a task whose evidence
log holds a fake phone number printed the inventory, refused (exit 1) and wrote nothing; with the finding allowed by
a registered chat bridge it wrote a bundle without `output.log`; importing that bundle printed "raw output not
carried" and `harness evidence show` printed `omitted, not verified`. The `--with-logs` path was not run by hand at
that point; its tests pass.

The deleted-branch failure was also seen: after the branch was removed on the remote, `pushed` still passed.

### What this cannot show

Both homes were on one machine. No task has been measured moving between two real computers, and a bundle proves that
bytes arrived unchanged, not that the sender's checks were good ones.

## Open questions

- Should a task that closes with `pushed` skipped say so in its closing line? Proposed: yes, one phrase.
