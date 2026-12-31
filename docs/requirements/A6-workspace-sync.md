# A6 · Work leaves the machine it was made on

[简体中文](A6-workspace-sync.zh-CN.md)

| | |
|---|---|
| Status | **built** |
| Release | 0.1; task bundles in 0.2.1 |
| Tracked by | [#235](https://github.com/Danceiny/harness/issues/235), [#268](https://github.com/Danceiny/harness/issues/268) |
| Read against | `0491cb0`, 2026-12-24; the handoff's evidence carried 2026-12-25 |

**Code and documents must be committed and pushed before a task closes; the task record moves only when someone
exports it.** The first half is a gate. The second is a decision: task records never enter a repository, so there is
no background sync. The export lists what it carries, refuses on common sensitive content, leaves raw logs behind
unless asked, and carries the evidence the handoff names as well as the evidence the record names — or says, at the
export and again at the import, which id it could not carry and why.

## Requirement and scope

Another machine can continue the work: it has the code, the shared documents and, when the task moves, its record.

Out of scope: how current the handoff is (A5), the form of its references (A7), and a mirror of evidence off the
machine (H2, [#181](https://github.com/Danceiny/harness/issues/181)).

## Design

### How it works today

- New tasks record each checkout, HEAD and fingerprints of index and worktree changes. Unchanged inherited files incur no verification, review, commit or push requirement. Editing, deleting or simply staging inherited content calls for an ownership check. Restoring HEAD can lose work. Legacy and moved tasks never infer a starting snapshot from current files.
- Paired Write or Edit events can identify another task's work in the same checkout. They must match the session, task, HEAD, index state and file content. Concurrent edits with missing evidence need reconciliation. The check never restores or commits files. Sensitive changes still need independent review. Verification uses full inputs and a real push still checks the whole worktree.
- By default the task commits its own changes and a remote-tracking branch must contain HEAD. A repository with no remote skips the default push check. An unreadable or removed remote does not establish delivery. An approved contract can change requirements.
- `.harness/local/` is ignored by Git. Task records and handoffs live in the engineer's home.
- `harness sync` moves nothing. It says where the records are and names the two commands that move a task.
- `harness task export` writes one JSON file: task, handoff, asks, and each evidence record the task record names, with
  a SHA-256 per file. It lists every file it would carry with its size and whether it travels; raw logs are not
  carried unless `--with-logs` is given (each record still carries its command, exit code, commit and the log's
  SHA-256 and size); common sensitive content refuses the export, naming where it is and never the value, and a
  person may allow each finding by id (`--allow-sensitive`), recorded in the bundle. `harness task import` checks
  everything before it writes, points the task at the local clone, marks a record without its log omitted, not
  verified, and refuses to overwrite.

### Per-repository delivery

Set `[git_delivery]` for the repository before task creation. Local exceptions need an accepted project contract. Editing a title or the configuration alone grants no exception. Omit the table for defaults. Choose one mode.

| mode | Required fields and evidence |
|---|---|
| `patch` | `patch` is an absolute path outside the checkout. The binary patch matches the complete task diff since its start, including new files |
| `commit` | A new local commit with no remaining uncommitted task files |
| `branch` | `remote` and `branch` name the repository and short branch. Its tip must match HEAD |
| `pr` | Also set `pr` to the exact HTTPS URL and record a PR readback at that revision on the task |

Local bare repositories are read directly. For network remotes use a branch query recorded on the same task within one hour. For example, with permission to read the topic branch on origin, run `harness prove -- git ls-remote --exit-code --refs origin refs/heads/topic`. The delivery check never contacts or publishes to the remote.

`harness dod check --no-run --json` and Stop inspect existing verification evidence. Repository items explain scope with `reason`, `ownership`, `paths` and `delivery_source`. Only executed checks carry timing. The [metrics script](../../scripts/dod-metrics.py) documents how to measure unnecessary verification and false refusals on the first close attempt at a fixed final state, separating retries and missing samples.

### Target

What must stay true:

1. Each changed repository must satisfy its own accepted delivery terms.
2. Import writes all or nothing.
3. A bundle says what it carries as clearly as what it leaves out.

Before writing, the export lists the files it will carry (with sizes) and refuses on likely secrets or personal
data ([#235](https://github.com/Danceiny/harness/issues/235)). It reads the handoff for evidence ids and either
carries those records or names them as missing ([#268](https://github.com/Danceiny/harness/issues/268)); an id the
record names and the store lacks still refuses the export, because the record is the sender's own claim, while an id
only the handoff names does not, because a task is often exported precisely when the agent that recorded it is gone.

### Decisions and alternatives

| Decision | Alternative | Why |
|---|---|---|
| Records stay in the engineer's home | Commit them to the repository | Decided by the owner on 2026-12-21. A record holds messages and grants that a repository's readers should not see |
| An explicit bundle | Sync homes in the background | Moving a task is rare, and sending data off a machine should be somebody's act |
| Ask Git's local view | Contact the remote at every stop | A stop must be fast and work offline |

### Failure modes

- **The remote branch was deleted under the default policy.** HEAD is still in the local remote-tracking branch, so `pushed` passes. Only a fetch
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
| Bundle | [bundle.rs](../../rust/src/bundle.rs) | `export`, `import`, `NOT_CARRIED`, `referenced_evidence`, `mentioned_evidence`, `MissingEvidence`, `prepare_export`, `ExportOptions` |
| Sensitive content check | [sensitive.rs](../../rust/src/sensitive.rs) | `Finding`, `scan_text`, `scan_value` |
| Commands | [work.rs](../../rust/src/commands/work.rs) | `cmd_sync`, `nothing to` |

### What is left

Nothing on this page's own target. A mirror of evidence off the machine is H2
([#181](https://github.com/Danceiny/harness/issues/181)), and no task has been measured moving between two real
computers.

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
| Handoff names evidence the record does not | The record and its log are carried; built |
| Handoff names evidence this store cannot produce | Listed as not carried with the reason, at the export and again at the import; the export still writes; built |
| An older bundle whose handoff names evidence it does not hold | Imports, and the import names what the receiver cannot open; built |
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

On 2026-12-25, on Linux, with the handoff's evidence carried: the 25 tests selected by `bundle::` pass. Four of them
are new, and each names the condition it fails on — the record and the raw log of an id named only in the handoff
being in the bundle byte for byte (`evidence_named_only_in_the_handoff_is_carried_in_the_bundle`), the same bytes
arriving in a second engineer's store so she can open what her handoff names
(`an_import_leaves_the_handoffs_evidence_in_the_receiving_store`), an id this store cannot produce being listed with
its reason rather than dropped (`evidence_the_handoff_names_and_the_store_lacks_is_listed_not_dropped`), and an older
bundle without the new field still importing and still telling its receiver
(`an_import_says_again_what_the_handoff_names_and_the_bundle_lacks`). The first was run against `01eeaf0` as well,
where it fails: the bundle there carries only the record's own id and nothing for the one the handoff names.

### What this cannot show

Both homes were on one machine. No task has been measured moving between two real computers, and a bundle proves that
bytes arrived unchanged, not that the sender's checks were good ones.

## Open questions

- Should a task that closes with `pushed` skipped say so in its closing line? Proposed: yes, one phrase.
