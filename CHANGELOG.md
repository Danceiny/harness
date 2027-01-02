# Changelog

[简体中文](CHANGELOG.zh-CN.md)

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.32] - 2027-01-02
- **What you type in Orca counts as yours, without the notes Orca puts above it.** <!-- cli fix typed-under-orca-notes -->
  A message that opened with such a note was left out whole, so what you typed under it reached neither digests nor the review of past requests. Now only the notes go, with their lists and what they quote. Where several people use one agent, what somebody else types stays out, now also where Orca does not say above the message that it is theirs. So does the rest of a message where it is not clear who wrote it or where your words begin ([what is sent](docs/sessions.md#what-they-are-worth-remembering)). Sessions that hold such words come up for review once more, also where nothing of yours was found in them before. What counts as an approval is unchanged.
  Where one session starts another in Claude's desktop app, where Orca dispatches work or begins some by itself, and where its agents write to one another, that text stands where a person types. `harness session distill` sent it to the model as your words, so a proposal could quote it as what you want, and `harness govern` counted it among your requests. Both now go by who began the turn and by how such text opens. The sessions stay in `harness session list` under the same titles; one in which nobody but a program spoke is not read. Where a tool does not say who wrote a message, it still counts as yours ([what is sent](docs/sessions.md#what-they-are-worth-remembering)). Proposals from before keep their mark: read the quote before you keep one. In `harness govern`, sessions with such work come up for review once more: what you decided stays decided, and what was open waits for that review.
- **A verification gate takes a machine-wide heavy slot.** <!-- cli fix gate-host-slot -->
  `harness verify` and `harness queue run` wait for a heavy slot in the shared engineer home before they take a place slot. Nested calls do not take a second slot.
- On macOS, less than 1 GiB of swap free, or swap at least 95% used, is critical even when the free-memory percentage still looks healthy. High swap use with room left is still not pressure by itself. <!-- cli fix mac-swap-critical -->
  The host-104 fixtures exit when their state directory or watched root is gone, so a killed test does not leave watchers behind (→ [host resources](docs/host-resources.md)).
- Route mixed messages by outcome. Direct operations need no separate task. Routing is on by default. <!-- cli feature intent-routing -->
- Preview ranked task matches without including candidates from another checkout. <!-- cli feature route-preview -->
- Resume a routing request interrupted after writing a task but before confirming the inbox entry without duplicating the task. <!-- cli fix route-recovery -->
- Observation windows no longer imply closure at expiry. Outstanding promises still block closure. <!-- cli feature observation-window -->
- Require a conclusion and reproducible evidence to close an investigation. <!-- cli feature responsibility-acceptance -->
- Reopen the same incident when new evidence contradicts a result, preserving earlier closure records. <!-- cli feature task-cycles -->
- Compare labelled routing trials offline and flag missing measurements. <!-- cli feature lifecycle-replay -->

## [0.2.31] - 2027-01-02
- LayerFS now invalidates standing checks when metadata for ignored dependencies is unreadable or a reported deletion has reappeared. <!-- cli fix layerfs-unreadable-dependency -->
- A task review now discovers nested repositories once, including in the engineering and test checks. Reopening it discovers current repositories again. <!-- cli fix review-shared-roots -->
- An unreadable directory or exhausted repository search budget stops a review that could otherwise miss work. <!-- cli fix review-incomplete-roots -->
- An unavailable Git diff is identified as missing evidence. An incomplete comparison can no longer report an empty review. <!-- cli fix review-missing-diff -->
- Clean task worktrees reuse the committed tree after checking the live index, submodules and untracked files. Dirty or ambiguous worktrees retain full snapshot checks. <!-- cli feature review-index-delta -->
- Reopening a review reuses frequently changed file counts when the history still matches, including in shallow clones. <!-- cli feature review-history-index -->
- Slow reviews keep a local breakdown of directory reads, child processes, Git and rendering. It contains only counters and durations. <!-- cli feature review-local-profile -->
- LayerFS workspaces with a complete change list in status avoid another round trip. Truncated previews still fetch the complete set. <!-- cli fix layerfs-inline-delta -->
- LayerFS refuses to reuse evidence on duplicate paths, stalled cursors and inconsistent change counts. <!-- cli fix layerfs-changing-pages -->
- Reviews of changes with no product code skip the 90-day product history scan. A rename from a product file still checks its old path. <!-- cli fix review-docs-history -->
- An agent's declaration that names a command is read by the tripwires first. A command that needs no approval files no request, and one that reads as a red line or another scenario is not filed under the name it was declared as. What the human types is filed as written. <!-- cli fix approval-declared-command -->
- `harness auth replay` reports `operation_chains`: which prompts asked again for the same operation, read by its pull request, branch, inputs or words, and what the earlier filing was when the later one opened. <!-- cli feature approval-operation-chains -->
- One yes covers one merge: in the same project, the same repository, pull request, head and method asked again in another shape, from another checkout or through a declaration, waits as the request already on file, spends its unspent yes when the command runs, and keeps a refusal the human chose. A changed head or method is a new question; a red line, a change freeze and a change on other machines are asked every time; a line that adds anything to the merge — or hides it behind a wrapper — is not the merge. `always` said to a declaration covers the merge however it is spelled. <!-- cli feature approval-one-merge-one-yes -->
- A contract question is answered once in a repository: what the human answered for the same words in another checkout settles a checkout that comes to them later, for a month after a yes; nothing is filed and nobody is asked again. <!-- cli feature approval-contract-per-repository -->
- The approval notice ends with an `Always:` line for an ordinary question about a target of its own — a recipient, a repository, a dependency line or the exact action: the `--always` form of the approval, and how many times that target was approved before. <!-- cli feature approval-always-line -->
- `operation_chains` in `harness auth replay` reads a push's mode and a dispatch's repository, keeps merges of another repository apart, counts under `chains` only the operations with a re-filing, and reports `same_second_ties`. <!-- cli fix approval-chains-hardening -->
- The shell reader reads a line as far as the shell does: the commands inside an arithmetic or parameter expansion, inside a here-document whose delimiter is not quoted, and inside a substitution that holds a `case` pattern, a here-document or a quoted substitution with a comment; a `#` no longer closes a `$(…)` early, a `${…}` no longer ends at a brace within its own substitution, an arithmetic the shell cannot read is the subshell the shell reads, and a block's output reaches the pipe after it. What lies deeper than the reader goes is kept and the gate refuses the line rather than run what it cannot see. Digits before `&>` are a word, as in the shell. Read as well, since each ran a second merge in a real shell while reading as nothing: a here-document whose delimiter is written `$'…'`, a document that ends in `\r\n`, a backtick escaped within double quotes, two here-documents on one line inside a substitution, `env`'s split string bundled with its own option (`env -iS '…'`), and a quote inside an expansion within double quotes and within a here-document. <!-- cli fix shell-reader-expansions -->
- A line whose program is not written as a name is refused, not guessed at: `${x}npm publish` is `npm publish` when `x` is empty. A variable the line itself sets is written out (`X=gh; $X pr merge 12` is the merge it is). Refused too is a line that bash and zsh end at different places — a quote inside an expansion inside double quotes — because what follows it is not one thing. <!-- cli fix shell-reader-named-program -->
- A merge is read as one only when its line is written in plain words — nothing the shell would expand, quote or group — beside at most a `cd` joined by `&&`, and with nothing after it: a pipe, `||` or `&` would put another command's exit status where the merge's is. A line that trips several wires, or a rule of the project's own, is asked for itself; a declaration the human types spends the yes as the action it is. <!-- cli fix approval-merge-plain-line -->

## [Desktop 0.0.6] - 2027-01-02
- Open sharing settings for an active task from the sidebar. <!-- desktop feature onboard-sidebar -->
- Join a verified organization directly from the full-category shortcut. <!-- desktop feature onboard-join -->
- Offer a one-time upgrade for older partial grants. <!-- desktop feature onboard-offer -->
- Keep the previous selection on Enter or refusal. <!-- desktop feature onboard-keep -->
- Choose a recipient interactively for a personal checkout. <!-- desktop feature onboard-select -->
- Share personal project aggregates with a connected team. <!-- desktop feature onboard-team -->
- Contribute to reviewed community summaries without a team. <!-- desktop feature onboard-community -->
- Keep separate settings for different clones of the same repository. <!-- desktop feature onboard-isolate -->
- Suspend linked project uploads when team consent changes. <!-- desktop feature onboard-stop -->
- Check whether sharing is limited to the current project. <!-- desktop feature onboard-status -->
- Discard the previous destination's pending data when switching recipients. <!-- desktop feature onboard-switch -->

## [0.2.30] - 2027-01-02
- Join a verified organization directly from the full-category shortcut. <!-- cli feature onboard-join -->
- Offer a one-time upgrade for older partial grants. <!-- cli feature onboard-offer -->
- Keep the previous selection on Enter or refusal. <!-- cli feature onboard-keep -->
- Choose a recipient interactively for a personal checkout. <!-- cli feature onboard-select -->
- Share personal project aggregates with a connected team. <!-- cli feature onboard-team -->
- Contribute to reviewed community summaries without a team. <!-- cli feature onboard-community -->
- Keep separate settings for different clones of the same repository. <!-- cli feature onboard-isolate -->
- Suspend linked project uploads when team consent changes. <!-- cli feature onboard-stop -->
- Check whether sharing is limited to the current project. <!-- cli feature onboard-status -->
- Discard the previous destination's pending data when switching recipients. <!-- cli feature onboard-switch -->
- **A task whose folder is gone can be checked and closed again.** <!-- cli fix task-folder-gone -->
  A worktree can be removed or given back while its task is open. After that nothing could check the task:
  `harness dod check` and `harness done` ended with `cannot tell what project … is`, or with `cannot read git status`.
  Now they say that the folder is gone and which command helps. `harness task focus <id>` in another checkout of the
  same repository takes the task along, and says so in one line and in the task's log. Its change still counts from
  where the task began. The task stays where it was while its folder is there, in another repository, and in a checkout
  that lacks some of its commits, which are then named. When harness gives a worktree back, it names the open tasks
  that were checked there ([how](docs/concepts.md#task)).

## [0.2.29] - 2027-01-02
- Allow a longer startup window for a LayerFS mount while keeping status queries short. <!-- cli fix layerfs-mount-timeout -->
- Use the same checkout snapshot for task review, sign-off instructions and scope. This avoids rescanning the entire checkout and rerunning declared input commands. <!-- cli fix review-snapshot -->
- Match retries across upgrades using sealed full commands. A shortened display alone never clears a failure. <!-- cli fix review-legacy-retry -->
- Warn on resume if an earlier failure can no longer be verified, without displaying untrusted content. <!-- cli fix resume-unverified-failure -->
- Avoid launching the Git shell frontend for each recursive submodule inventory when the builtin returns a supported result. <!-- cli fix submodule-status-cost -->
- Keep the full first submodule revision and paths with spaces in verification keys. Unreadable or conflicted submodule state prevents reuse. <!-- cli fix submodule-input-identity -->
- Prefer a matching, available LayerFS baseline from the first new lane. A named or previously assigned worktree keeps its identity. <!-- cli fix layerfs-first-lane -->
- Explain when a missing, outdated or unreadable LayerFS baseline makes an automatic lane use Git. <!-- cli fix layerfs-fallback-reason -->
- Refuse verification reuse when a directory name also matches another submodule with a Git ref description. <!-- cli fix submodule-path-collision -->
- Show how each lane obtained its checkout in the lane list and JSON output, including caller-supplied worktrees. <!-- cli feature lane-list-backend -->

## [Desktop 0.0.5] - 2027-01-02
Changes in the bundled CLI since Desktop 0.0.4.
- Select every permitted category for a connected team in one step. <!-- desktop feature bundled005-all -->
- The full consent prompt explains that a list replaces the selection. <!-- desktop fix bundled005-subset -->
- Verify the persisted choice and show effective coverage after enrollment. <!-- desktop fix bundled005-receipt -->
- Status names missing categories separately from the administrative ceiling. <!-- desktop feature bundled005-missing -->
- Separate explicit refusals from incomplete acceptance checks with the same exit code. <!-- desktop fix bundled005-refusal -->
- Local preview distinguishes classified results from older attempts. <!-- desktop feature bundled005-preview -->
- Share aggregate acceptance results only with operation reporting enabled. <!-- desktop feature bundled005-reporting -->
- Manual drive, scheduled work and lanes now exclude duplicate execution on a checkout. <!-- desktop fix bundled005-simultaneous -->
- A surviving runner group keeps its claim even when the driver exits. <!-- desktop fix bundled005-orphan -->
- Do not create execution lock files for homes without claims. <!-- desktop fix bundled005-idle -->

## [0.2.28] - 2027-01-02
- Enable all permitted categories in one action for an existing team connection. <!-- cli feature enable-team-all -->
- Remove the partial selection example from the full consent prompt and explain exact replacement. <!-- cli fix explicit-subset -->
- Verify saved choices and show actual coverage instead of only reporting send mode. <!-- cli fix consent-receipt -->
- Expose missing categories independently of administrative limits in status. <!-- cli feature missing-categories -->
- Distinguish a negative check verdict from a refusal even when both return code 2. <!-- cli fix gate-classification -->
- Inspect local check and closure outcomes with historic attempts marked unclassified. <!-- cli feature local-verdicts -->
- Show typed acceptance outcomes in the private operations dashboard without exposing task contents. <!-- cli feature operation-verdicts -->
- See the exit rate for commands excluding automatic hooks. <!-- cli feature non-hook-rate -->
- Keep policy stops out of approval prompts. <!-- cli fix policy-stop -->
- Deduplicate contract notices. <!-- cli fix contract-notices -->
- Prevent drive, lanes and the scheduler from claiming the same execution concurrently. <!-- cli fix execution-claim -->
- **One execution claim shared by manual drive, background lanes and scheduled dispatch.** <!-- cli fix unified-execution-claim -->
  `harness drive`, `harness lane start` and `harness schedule --once`/`--watch` take one claim per task and checkout before a writer starts, so two entries cannot write the same task at once and two simultaneous applicants leave exactly one holder. A holder is handed over only after the liveness rules confirm it ended: a live pid is never preempted, a runner group outliving its driver still holds the claim, an unreadable or unrecorded holder is reported as unknown and refused, and an expired lease is named without counting as proof of exit. Every holder records a generation, only the active generation may record an outcome, and a late result of an older generation is refused (see [global scheduling](docs/global-scheduler.md#one-execution-claim)).

## [Desktop 0.0.4] - 2027-01-02
Changes in the bundled CLI and Mac build.
- The bundled CLI remembers selected telemetry categories per destination. <!-- desktop feature desk004-scope -->
- Upgrades preserve older partial grants without enrolling users in new business metrics. <!-- desktop fix desk004-legacy -->
- An older client writing shared state no longer erases the newer category selection. <!-- desktop fix desk004-mixed -->
- Narrowing a grant removes excluded counters from queued reports while preserving eligible receipts. <!-- desktop fix desk004-queue -->
- Managed workspaces can cap categories regardless of individual selections. <!-- desktop feature desk004-ceiling -->
- Branch reviews include the checks attached to the task. <!-- desktop feature desk004-review -->
- Resuming work surfaces previously missed check failures. <!-- desktop feature desk004-resume -->
- Delivery reports combine effort across repositories for a single business outcome. <!-- desktop feature desk004-delivery -->
- Policy stops stay out of the approval queue. <!-- desktop fix desk004-policy -->
- An approval timeout no longer teaches the system that a user deliberately refused. <!-- desktop fix desk004-timeout -->
- Mac builds work with Rust 1.96 again. <!-- desktop fix desk004-build -->

## [0.2.27] - 2027-01-02
- Choose telemetry categories once per destination. Future metrics in a selected category inherit the same choice. <!-- cli feature category-consent -->
- Preserve prior sharing and pending receipts through one optional migration review. <!-- cli feature category-migration -->
- Restrict uploads by device, workspace and private organization category lists. <!-- cli feature category-ceilings -->
- Inspect observed categories and protocol mix across deduplicated organization batches. <!-- cli feature category-coverage -->
- **Surface missed failures on resume and include task checks in branch reviews.** <!-- cli feature delivery-defaults -->
  Closure and period reports summarize checks and retries automatically. Authorized collectors receive aggregate counts for the private dashboard.
- **Prepare a delivery review with earlier failures and track recipient outcomes.** <!-- cli feature delivery-review -->
  Record human work, waiting, versioned capability receipts and rollback separately. Ordinary task reviews retain prior failures after a rerun passes.
- **Measure effort per qualified delivery across repositories.** <!-- cli feature delivery-cost -->
  `harness record --deliveries FILE --json` reads an explicit local cohort, counts failed attempts, keeps missing costs unknown and checks follow-up evidence before comparing matched runs.
- Show a native placeholder before WebKit paints and keep a loading view until tasks arrive. <!-- desktop fix desktop-startup-first-paint -->
- Inspect or copy startup timings from the Mac menu bar, even if the workbench is unavailable. <!-- desktop feature desktop-startup-diagnostics -->
- After a WebKit content process crash, the window reloads automatically. Repeated crashes stop at a manual retry. <!-- desktop fix desktop-renderer-recovery -->
- A failed workbench module now offers an immediate retry inside the window. <!-- desktop fix desktop-module-retry -->
- See the last sync time and read-only task counts during startup when a recent summary belongs to the selected account. <!-- desktop feature desktop-count-snapshot -->
- Paired phones and the desktop share in-flight reads without locking the desk during a CLI call. <!-- desktop fix desktop-phone-reader -->
- A change made while tasks are loading invalidates the older result before it can replace the new task state. <!-- desktop fix desktop-stale-write -->
- Unchanged background polls no longer refresh the task view merely because the clock advanced. <!-- desktop fix desktop-unchanged-poll -->
- A missing governance module no longer blocks other pages. Retry it from Task governance. <!-- desktop fix desktop-lazy-governance -->
- Reload a stalled window from the Mac menu bar without quitting the app or stopping phone access. <!-- desktop fix desktop-manual-reload -->
- **What a task started is found and given back from any directory.** <!-- cli fix leases-by-task -->
  A lease registered for a task from another project, or from outside any project, was invisible to the task's `leases`
  item and to `harness gc --task`: the server still ran, the item said `PASS` and the task could be finished. Both now go
  by the task. Only what is registered for that task is given back; what belongs to another task, to none, or was found by
  a hook in another project, stays. Without `--task`, `harness gc` does what it did. `harness gc --task` works where there
  is no project, and there `harness lease add` counts what it registers for the task in hand. The `--cleanup` command of a
  lease now runs in the workspace the lease was registered in, or in that directory when there was no project, and no
  longer in the project you give it back from. When that place is gone, `harness gc` runs it in an empty directory, because
  in another checkout the same names are other things, and says so; `harness lease release <id>` runs it where you are. A
  task that moved to another checkout no longer needs `gc --all`.
- **Successful jobs now reclaim cold caches by default.** <!-- cli feature default-cold-caches -->
  `harness resource run` selects Go, TypeScript, Rust, Gradle, PHPUnit or Python from the tool
  invoked and collects rebuildable entries unmodified for seven days while idle.
  Set HARNESS_RESOURCE_AUTOCLEAN=off to disable. [Scope and preview](docs/host-resources.md).
- Recover cold workspace caches automatically when disk space runs low. Active builds take priority. <!-- cli feature cache-pressure-recovery -->
- **Preview build caches across worktrees in one command.** <!-- cli feature workspace-cache-reclamation -->
  `harness resource prune --under ~/work` discovers nested caches and reports bytes by root.
  Add --apply to collect in batches. [Scope and limits](docs/host-resources.md).
- **`--task` takes a part of a task id in every command that uses it, as its help says, and refuses a task that does not exist.** <!-- cli fix task-option-names-a-task -->
  `prove`, `auth request`, `worker use`, `worker deliver`, `evidence list` and `archive` took the words as typed: a run
  proven for `load-test` was kept under `load-test`, and the evidence of the task did not show it. A name that fitted no
  task went through without a word, also in `verify` and `report`, which then went on without the task. A part of an id
  now becomes the whole id. A name that fits no task, or more than one, is an error: nothing runs and nothing is
  recorded. The whole id of a task that was handed to somebody else is refused too, also when another id begins with it.
  `team wake` and `decision propose` refused a part of an id and take it now, and `harness clock --task` works outside a
  project. Without `--task` nothing changes. The evidence of a task that is no longer here is still listed under its
  whole id, and the list says so. What was recorded earlier under a part of an id keeps that name;
  `harness evidence list` shows it.
- **Cleaning up after the tests no longer hits a run that is still going, and nobody waits for it.** <!-- test gate-leaves-nothing-behind -->
  `scripts/rust-test.sh` deletes what a killed run left behind, and asks `ps` whether that run is over. In a sandbox on a
  Mac `ps` cannot start, and in another time zone or language it tells another start time: then a run that was still going
  lost its directory, tests and all. Now `ps` has to find the run that asks as well, and a process of that number that runs
  the script counts as that run. Where nobody can tell, or something that a test started still names the directory, it goes
  after two days without anything new. The removal goes on in the background, the big files first. Before, the next run
  waited for it, with its slot and its time limit running, and a run that was stopped had a few seconds for it: a busy Mac
  whose security software looks at every file removes as few as eight in a second. What another user's run left stays, and
  so does what does not say whose it is.
- **Send one contract notice when checkouts ask together.** <!-- cli fix contract-delivery-race -->
  A slow channel could receive the same question once per checkout. Checkouts now wait for
  the delivery receipt and can retry a failed send. Approval replay counts requests and
  cancellation messages separately, including cards shared across checkouts.
- **Give agents a specific check before they ask.** <!-- cli fix approval-context-check -->
  A protected push around an input block or a pinned merge inside a proof can prompt a check.
  A contrary example in the same project suspends that clue. Replay separates these estimates,
  repeat checks and missed quick withdrawals. Filings in the same second now train together
  so request IDs cannot change a prediction.
- **Keep one approval request for a pinned merge.** <!-- cli fix approval-pinned-order -->
  The method, repository and full head can appear in any order after the PR number.
  The command must match exactly at execution. Manual decision counts exclude unconfirmed
  terminal stops. Withdrawal forecasts separate returned approvals from unanswered requests.
- **Check the PR head before sending a merge question.** <!-- cli fix approval-declaration-retries -->
  Standard tasks can check an unpinned declaration first. A matching counterexample suspends
  the hint. With an explicit repository, a pinned declaration can prepare one single-use
  question even when counting is on. Identical retries respect a fresh explicit refusal.
  Terminal reminders have a separate timer so the first available form can still appear.
- **Explain which approval predictions changed.** <!-- cli fix approval-replay-provenance -->
  Compare the merge candidate with previous abstentions and count lost correct predictions.
  Unrelated requests without a project no longer teach each other. Review changes on retry
  preserve earlier inputs for the offline comparison.
- **Separate policy stops, timeouts and expired approvals in replay.** <!-- cli fix approval-wait-recovery -->
  The end of a task's wait budget leaves the request open. Concurrent retries share one form
  suggestion for five seconds when the initial wait ends.
- **Keep terminal defaults out of approval training.** <!-- cli fix approval-keyboard-default -->
  Empty input, EOF and a mistyped target still prevent execution. Only explicit new refusals
  teach a negative preference. Legacy terminal records alone cannot validate refusal detection.
- **Check the PR result before repeating a spent merge request.** <!-- cli fix approval-spent-merge-check -->
  An exact retry on the same task and checkout first checks the outcome. A merge retried outside
  its original proof command can also prompt a check. A fresh execution still needs
  authorization. Approval replay separates withdrawals after an answer and excludes late predictions
  from graded observations. A separate offline comparison tests a cold-start hypothesis for pinned merges.
- **Work that another session hands out no longer counts as something you said.** <!-- cli fix given-is-not-said -->
  Where one session starts another in Claude's desktop app, and where Orca dispatches work, the instructions stand where a person types. `harness session distill` sent them to the model as your words, so a proposal could quote them as what you want, and `harness govern` counted them among your requests. Both now go by who began the turn and by how such instructions open. The sessions stay in `harness session list` under the same titles; one in which nobody but a program spoke is not read. Where a tool does not say who wrote a message, it still counts as yours ([what is sent](docs/sessions.md#what-they-are-worth-remembering)). Proposals from before keep their mark: read the quote before you keep one. In `harness govern`, sessions with such work come up for review once more: what you decided stays decided, and what was open waits for that review.
- **What you type while Qoder is at work counts as yours.** <!-- cli fix typed-while-qoder-works -->
  It was left out of digests and of the review of past requests. Sessions that hold such words come up for review once more.
- **Start from documents and a goal, then reuse a reviewed method across roles.** <!-- cli feature scoped-org-methods -->
  [Field work and workflows](docs/workflow.md) check source material without Git and use the current project's
  capabilities for live checks. A private suggestion needs submission and role review. Public and directed editions
  need separate confirmation and local adoption. Verified withdrawals take effect on sync.
- **The report of a subagent no longer counts as the human's word.** <!-- cli fix agent-reports-are-not-messages -->
  The report of a subagent and the message of another session were logged as messages from the human (`M-1`), and a
  command that asks for the human's word with `--from` took them for it. They are no longer logged, and what the human
  wrote in the same prompt still is, also when it names a tag of the agent tool. Reports logged before stay in the log,
  and `harness inbox list --all` marks them. Every command that takes the human's word now refuses them and says why.
  A report no longer starts a new turn: refused stops add up until the human writes again (`max_blocks_per_turn`)
  ([details](docs/concepts.md#inbox-the-front-desk)).

## [0.2.26] - 2027-01-01
- Record desktop workbench action outcomes separately from CLI exits. <!-- cli feature desktop-observations -->
- Track Orca panel and workbench interactions without passing work content. <!-- cli feature orca-observations -->
- Distinguish plugin panel opens, refreshes and drafts. <!-- cli feature plugin-panel-observations -->
- Count integration tool results separately by fixed action. <!-- cli feature plugin-mcp-observations -->
- Measure qualified delivery without nudges and without decisions using matched denominators. <!-- cli feature autonomous-closure -->
- Accept declared idea, delivery, trial, sale and feedback milestones without customer data. <!-- cli feature reported-milestones -->
- Record measured human effort in four bands independently from decision counts. <!-- cli feature measured-attention -->
- Separate observed seven-day rework and explicitly stable deliveries from missing follow-up. <!-- cli feature seven-day-observations -->
- Report explicit helpfulness with an observed feedback denominator. <!-- cli feature feedback-observations -->
- Keep statistics available during interactive consent and respect concurrent withdrawal. <!-- cli fix consent-writer-lock -->
- Combine one-shot cache read, request outcome and command counters into one update. <!-- cli fix lookup-write-coalescing -->
- Read organization settings from the private GitHub profile with legacy compatibility. <!-- cli feature private-org-settings -->

## [0.2.25] - 2027-01-01
- Submit one idempotent batch for the selected project or explicitly include all authorized projects. <!-- cli feature batch-project-scope -->
- Run background governance when capacity remains after user work, or use scheduled and manual modes. <!-- cli feature spare-capacity -->
- Bind permission to a named scribe and allow project overrides without granting model access on local scans. <!-- cli feature scribe-consent -->
- Reserve daily usage before dispatch and enforce a separate ceiling for verification. <!-- cli feature governance-budget -->
- Recover interrupted work without blindly resending calls whose outcome is unknown. <!-- cli feature governance-recovery -->
- Record explicit reuse of a governance result separately from recall and display. <!-- cli feature governance-citation -->
- Estimate net savings from cited, price-matched comparisons after governance costs. <!-- cli feature governance-estimates -->
- Sample independently by project, output type and redacted source length. <!-- cli feature governance-strata -->
- Compare requirements extracted from the original and the summary without executing the task. <!-- cli feature governance-replay -->
- Exclude confirmed omissions from future recall and recheck ambiguous cases. <!-- cli feature governance-withdrawal -->
- Generate a replacement for a withdrawn result and require verification before reuse. <!-- cli feature governance-repair -->
- Show batch progress and completion counts after submission, including skipped and uncertain items. <!-- desktop feature batch-report -->
- Compare an individual compact result with the matching source version. <!-- desktop feature batch-diff -->
- Pause, resume, cancel or force-stop a selected batch without stopping other projects. <!-- desktop feature batch-control -->
- Inspect usage, reuse and estimated savings over time. <!-- desktop feature governance-trends -->
- Request a targeted quality check and inspect its verdict. <!-- desktop feature governance-recheck -->
- Configure inherited scheduling policies and budget overrides in the workbench. <!-- desktop feature governance-settings -->

## [0.2.24] - 2027-01-01
- Inspect individual registered operations, including update actions and hook events, without recording arguments. <!-- cli feature operation-counters -->
- Count individual follow-up frames and MCP tool outcomes independently of process exit. <!-- cli fix stream-request-outcomes -->
- Distinguish missing cache files from unreadable files, and measure reads down to a millisecond. <!-- cli fix lookup-read-errors -->
- Measure task closure against the four existing economic checks jointly, with unknown scores kept separate. <!-- cli feature closure-outcomes -->
- Report coarse token bands for explicit task usage reports and keep unknown usage distinct. <!-- cli feature usage-bands -->
- Keep the original UTC day of delayed reports and preserve ratios across batch splits. Update self-hosted receivers first. <!-- cli fix observed-day -->
- Surface queue and writer-lock loss on graceful stream shutdown. <!-- cli feature stream-loss -->
- Preserve the original sharing scope on upgrade. Voluntary users can explicitly opt into expanded aggregate reporting. <!-- cli feature scoped-outcomes -->
- Recognize organization origins in large Git configs while rejecting ambiguous origins. <!-- cli fix large-organization-config -->
- Enrolled organizations can send eligible aggregates immediately with `harness telemetry send-now`. <!-- cli feature organization-send-now -->
- An explicit `harness self update` can now move a copied source installation to a newer verified release. Background checks leave it alone and rollback restores the build origin. <!-- cli fix source-explicit-update -->
- Review missing project tasks with `harness gc --tasks`, confirm groups and look up preserved verdicts by original ID. <!-- cli feature task-gc-archive -->

## [0.2.23] - 2026-12-31
- Inspect all saved team settings offline. <!-- cli feature organization-list -->
- Stop voluntary team sharing even after deleting the checkout. <!-- cli feature organization-disconnect -->
- Test private team access before enrollment without uploading any statistics. <!-- cli feature organization-check -->
- Join optional organization statistics from a terminal without a managed device. <!-- cli feature organization-consent -->
- Keep consent, queues and counters separate for different GitHub organizations. <!-- cli feature organization-isolation -->
- Check active membership and the approved destination again before sending each team batch. <!-- cli feature organization-revalidation -->
- **A killed Rust test run no longer leaves its temporary directory behind for the next run to miss.** <!-- cli fix rust-test-orphan-dirs -->
  `scripts/rust-test.sh` records the run's pid, start time and checkout in its temporary directory. The next run removes a directory only when that owner is gone and no process still names it. A directory without that record is left alone. `kill -9` still skips the exit trap; the leftover is collected on the following run instead of staying until someone deletes it by hand.
- **A gate stops with its run.** <!-- cli fix gate-stops-with-its-run -->
  When `harness verify` or `harness prove` ran out of time, a command started through `harness queue run`, as
  `make verify` is here, ran on in the background until it was done. Other checkouts waited for its slot, or ran
  their gate beside it. Now the command and everything it started stop, and then the slot is free. Ctrl-C, `kill`
  and a closed terminal do the same, for `harness queue run` itself too. `kill -9` cannot: the command runs on and
  keeps its slot, as before ([why](docs/architecture.md#heavy-gates-take-a-place-slot)).
- Four or more lanes prefer a pinned LayerFS baseline and keep Git branches for Claude Code, Codex and Orca. <!-- test layerfs-lanes -->
- Mac releases now target Apple Silicon only. Intel Mac users can build the CLI from source with `--source`. Both Linux architectures remain available. <!-- cli fix apple-silicon-only -->
- **The desktop app ships for Apple silicon only.** <!-- docs fix desktop-intel-dmg-removed -->
  The Intel disk image is no longer offered: `docs/desktop.md` links `Harness-arm64.dmg` alone. The packaging script and the disk-image workflow already refuse anything but `aarch64-apple-darwin`. Intel Mac users build from source with `install.sh --source`.
- **The Rust tree is formatted with rustfmt's defaults, and `scripts/fmt-debt.txt` is empty.** <!-- cli fix fmt-debt-paid -->
  Every file that list named is formatted on its own. The `fmt` part of `make verify` is red for any unformatted file; the list may only shrink, and nothing is left on it. The scan of the dispatch tables now reads an arm rustfmt wrapped onto the next line.
- **`harness gc` can give back a registered worktree that git used to refuse (Fixes [#763](https://github.com/Danceiny/harness/issues/763)).** <!-- cli fix gc-worktree-exceptions -->
  A clean tree that holds submodules is removed after harness has shown the submodules hold no work of their own; git refuses that tree without `--force`, and `--force` is used only then, never to override a lock that names a reason. A leftover lock — no reason, or `initializing` once the tree is formed — is unlocked first. The removal is asked of the worktree's own repository, so a recorded root that has gone, or that named a parent checkout, no longer keeps the tree with `No such file or directory` or `is not a working tree`.
- **The MCP instance scan waits for `lsof` as long as it waits for `ps`.** <!-- cli fix mcp-lsof-patience -->
  On a busy Mac `lsof` often needs more than five seconds. The scan then treated every stdio peer as unchecked, and a server whose client had gone stayed `unknown` instead of `orphan`.
- **The Orca plugin's `--try` demo installs the release the plugin itself ships.** <!-- cli fix orca-demo-pin -->
  `orca/handoff.sh` was still pinned to v0.2.3 and to that release's installer digest, while `orca/src/version.ts`, the installer digest in `orca/src/commands.ts` and the release the panel installs had all moved to v0.2.22; `orca/README.md` and the panel's confirmation named v0.2.3 as well. The demo now downloads v0.2.22 and verifies the digest `commands.ts` trusts, the worker copy is regenerated with `node orca/embed-demo.mjs`, and `node orca/demo-smoke.mjs` refuses a demo pinned to another revision or another digest, reading both from the sources that own them. Its evidence assertions accept the `(E-…) FAIL(1)` line v0.2.22 prints.
- **`harness schedule --rank rec05` orders ready tasks by REC-05: promotion after four hours, damage from observed harm, a reason for every pair (Refs [#707](https://github.com/Danceiny/harness/issues/707)).** <!-- cli feature rec05-rank-ordering -->
  `rust/src/schedule_rank.rs` is a faithful Rust port of `experiments/rec-05/schedule.py`: the same 17 fixtures and 2 closed-loop scenarios replay against their hand-written expectations (`cargo test --test schedule_rank`, table in the test output). With `--rank rec05`, `harness schedule` uses it: a task ready for `promote_after` (14,400 s) is promoted ahead of every later arrival, otherwise ready tasks go by actual damage (observed harm on the tasks a unit serves or blocks along `needs`/merge edges, each source counted once, cycles named on both sides), then ready time, then key; each row carries `rank`, `lane`, `promoted`, `rec05_damage`, `ahead`/`behind` and the pair reasons. A cycle leaves both tasks waiting with `死锁：T-a → T-b → T-a` while independent work stays ready; a declared-urgent/P0 label with no observed harm has zero damage and ranks behind harmed and promoted tasks; continuous higher-damage arrivals cannot hold a task past its four-hour promotion. Without the flag the preview is unchanged (`--rank priority`). `cargo test --test rec05_rank` checks the same rules through the real binary in a scratch home.

## [0.2.22] - 2026-12-31
- Managed collectors can require a separate write-only bearer key. <!-- cli feature managed-ingestion-key -->
- Administrators can disable all optional breakdowns even if the collector requests them. <!-- cli feature managed-base-only -->
- Small deployments can choose the starting sampling probability before the first receipt. <!-- cli feature managed-initial-sampling -->
- Telemetry status shows when the active managed policy expires. <!-- cli feature policy-expiry-status -->
- Check the last confirmed delivery independently of the configured destination. <!-- cli feature collector-ack-status -->
- An invalid sampling receipt no longer discards the queued report. <!-- cli fix reject-invalid-receipts -->
- Manual flush during backoff preserves daily rotation and the original sampling decision. <!-- cli fix persist-retry-rotation -->
- **`harness gc` gives back leased worktrees that contain submodules, or carry a bare git lock.** <!-- cli fix gc-submodule-locked-worktrees -->
  `git worktree remove` refuses every worktree that contains an initialised submodule, even a clean one, and git refused locked worktrees too; `gc` reported them as KEPT and freed very little. After its own proof that nothing would be lost — the superproject plus every initialised submodule read on its own (no uncommitted change, HEAD held by a branch, no local branch or tag with a commit neither HEAD nor a remote holds) — `release_worktree` repeats the removal with `--force`, so the force rests on harness's promise, not git's. A dirty submodule holds the worktree, named with the count (`it has uncommitted changes in submodule mod (1 path)`), and is never forced away. A git lock that records a reason keeps the worktree and the release names the reason and `git worktree unlock <path>`; a bare lock with no reason recorded is released and removed on a clean leased worktree, and the release says so. Unleased worktrees are still only named, now showing a lock with or without a reason (Refs [#763](https://github.com/Danceiny/harness/issues/763)).
- Releasing a clean, remote-tracked or tagged task root registered by hand without a cleanup command keeps the checkout for final checks, including with submodules (#778).
- **`harness verify` says which parts ran and why, and the docs-only path is documented (Refs [#668](https://github.com/Danceiny/harness/issues/668)).** <!-- cli fix docs-only-verify -->
  A project whose gate declares `[[gates.part]]` now gets the selection reason on every `harness verify` line: the parts that ran and the changed files each reads, the parts that stood on an earlier pass, or why the whole gate ran instead (no receipt in this checkout yet, a fresh worktree, a path no part reads, mixed parts, a pending contract change under the terms in force, or `--whole`). A pending contract change never scopes to a part; the whole gate runs until the human accepts it. `harness verify --part ID` is labelled a development check that never counts toward `harness done`. New tasks and the session brief carry a docs-only hint (run `harness verify`; do not pre-compile all targets; `make docs-check` is a development check), and AGENTS.md, CONTRIBUTING.md, docs/concepts.md and docs/cli.md state the path in both languages.
- **`harness schedule` lists one de-duplicated task list across an engineer's projects, with a reason for every waiting task and corrupt records named apart (Refs [#706](https://github.com/Danceiny/harness/issues/706)).** <!-- cli feature unified-task-list -->
  The preview now runs `harness schedule` over one task per id, across every project of the current engineer: `ready` holds what can start, `waiting` holds the rest with `reasons` (a human hold, `paused`, a block with its need and ask, an unmet dependency, a missing or absent project root). A paused task is never in `ready`. Records that cannot be read, carry an unknown state or disagree with their directory are reported once each under `gaps` and never listed as tasks; `harness govern scan` and `harness govern overview` report the same gaps. Only the current engineer's home is read; another engineer's tasks on the same machine never appear. `cargo test --test unified_task_list` checks this through the real binary in a scratch home.
- The offline workspace replay prices preparation, checks target dependencies and keeps disconnected attempts unknown ([#539](https://github.com/Danceiny/harness/issues/539)). <!-- test workspace-route-cost -->

## [0.2.21] - 2026-12-31
- **Optional aggregate diagnostics for command families and follow-up delivery.** <!-- cli feature aggregate-telemetry -->
  Personal installs start off. Inspect [local statistics](docs/telemetry.md) or use a managed internal collector. Official collection remains disabled.
- **The deadline tests start a child only while the serial lock holds a real `PATH`.** <!-- cli fix deadline-test-path -->
  Another unit test can replace `PATH` with a directory that has no `sh`, and the gate then failed because the child never started.
- **A teammate who joins the shared git repository tells the others.** <!-- cli fix exchange-join-notice -->
  Following a push now syncs when a member first appears, so `@name` can be addressed without a manual sync.
- **`harness exchange join` accepts the engineer id this machine already uses.** <!-- cli fix exchange-join-long-id -->
  A default id longer than an exchange name is shortened and kept distinct, so joining asks for the human's word instead of refusing the name.
- **Plans now carry a format version; old plans and tasks are read without a migration step, and an unknown format is refused rather than misread (Refs [#611](https://github.com/Danceiny/harness/issues/611)).** <!-- cli feature plan-format-migration -->
  `PLAN.md` progress footers and the task's `plan` index record format v1. Plans written by 0.2.18–0.2.20 (untagged footer, no index `format`) read as v0 and upgrade on the next save, keeping `.PLAN.previous`. A v2 or unknown tag is refused by name without overwriting; a torn footer stays a recoverable `conflict`. Tasks that predate formal plans load unchanged and are opted in only by an explicit save. Old review receipts are not reused (`invalid`), and an old `revise` without the current format is not current. Bundles import as v0 and are written as v1.
- **A correction and a handoff now replay in both directions between Codex and Claude Code (Refs [#611](https://github.com/Danceiny/harness/issues/611)).** <!-- cli feature plan-cross-host-replay -->
  Each host runs fresh sessions against the same engineer home and checkout: a plan saved or reviewed by one host, a human `change`/`decision` correction triaged on the task, a checkpoint, a torn `.PLAN`, a missing review evidence record or missing author evidence is observed and refused by the other host's hook until repaired and re-reviewed. Review refuses a classed correction until it has a non-sensitive `--note`.
- **The planning experiment reports insufficient evidence and no rollout when live held-out observations are missing (Refs [#611](https://github.com/Danceiny/harness/issues/611)).** <!-- cli feature plan-heldout-no-rollout -->
  `experiments/plan-quality/evaluate.py` counts only traces declaring `provenance: "live"`; fixtures, synthetic or undeclared traces, missing rows or a missing valid Grok Build reference leave a host `insufficient` with reasons, calibration always reports `calibration`, and `expand` requires both hosts passing live. The README adds the held-out checklist and the explicit conclusion: no held-out run, no rollout based on fixtures.
- **The team owner can name the git repository members share.** <!-- cli feature team-exchange -->
  `harness team exchange <repository>` writes the address on the signed roster. Members join it as their team name when
  they join the team, when the roster arrives, or when `harness team join` repairs the setup, with following of a push
  turned on. A member already joined to another repository stays there. A git permission failure leaves the team network
  up and says what git refused. `harness team leave` leaves that repository when this machine joined it for the team
  (→ [a team's network](docs/team-network.md)).
- **The REC-05 replay baseline is guarded by path and content, and only an explicit single-sample update writes it (Refs [#722](https://github.com/Danceiny/harness/issues/722)).** <!-- test replay-baseline-guard -->
  `experiments/rec-05/results/baseline.json` lists `policy.json` and every file under `fixtures/`, `scenarios/` and `results/` with its SHA-256. A normal replay compares the paths and contents before and after the run and fails, naming the path, on any file rewritten, added, deleted or renamed — including a write made while the replay runs; `--write`, which rewrote the whole recorded result, is gone. `python3 -B replay.py --update SAMPLE` names exactly one fixture or scenario and rewrites only that sample's entry in `results/replay.json` and the digests it moved; an unknown sample, a changed file outside the selection, a selected sample whose expectation fails, a stale result of another sample, or two `--update` flags are refused and nothing is written. 19 new tests (82 in all) hold the clean pass, deliberate rewrite, addition, deletion and rename, the old flag, and the update touching only the named sample; the golden corpus already holds the same rule in `rust/tests/support/baseline.rs` (`HARNESS_GOLDEN_ACCEPT=<case id>`).
- Replay project and host budgets, service leases and measured scratch storage reclamation ([#538](https://github.com/Danceiny/harness/issues/538)). <!-- test workspace-budget-replay -->
- **An authorized teammate can handle a blocker and resume the original task ([#762](https://github.com/Danceiny/harness/issues/762)).** Opt in per member and project. The CLI listener checks a signed resolution in an isolated worktree before continuing locally. <!-- cli feature team-assist-resume -->
- **A paused task no longer sends its session back to a to-do list it was told to stop (Fixes [#494](https://github.com/Danceiny/harness/issues/494)).** <!-- cli fix paused-task-todo-exemption -->
  After `harness task pause` (or an inbox message triaged `--kind stop`), focus and the task's session claim were cleared, so the Stop gate saw no task and still refused a reply that ended on a `TODO` list. A held pause now records the session it takes the task from in `paused_session` (the session running the pause, or — when a person pauses at a terminal with no session of its own — the session that held the task), and an unclaimed task paused at a terminal is adopted by the session whose turn began on it. The todo and handoff challenges treat that paused task as paused, so the session is let go; another session's Stop is still challenged, a paused task is never offered as in hand or as a queue candidate, and pauses without a hold (focus moved) exempt nothing.
- **First-time `harness init --id` avoids unnecessary Git starts.** <!-- cli fix init-git-starts -->
  In a plain checkout with no session history, package manifests or relationship clues, adoption now starts zero Git processes. Checkout detection still fails safely when the repository is ambiguous. On Macs with active Endpoint Security extensions, the test runner defaults to at most eight parallel groups to limit startup contention. Explicit job settings still take precedence.
- The optional frontend experiment reuses verified offline builds across clean Git worktrees and links each hit to its original execution ([#537](https://github.com/Danceiny/harness/issues/537)). <!-- test frontend-worktree-reuse -->
- **`dod check --no-run` no longer rescans the parent tree for uninitialised submodules (Refs [#746](https://github.com/Danceiny/harness/issues/746)).** <!-- cli fix dod-check-submodule-slow -->
  A submodule whose status is `-` (not initialised: its directory holds no repository of its own) no longer gets `git status` and a content id asked in that directory — git there resolved to the superproject and scanned its whole tree, once per uninitialised submodule; its path, pinned commit and an `uninitialised` token are folded into the cache key instead, and initialised dirty submodules still change the key and force a miss. Baseline paths of old `task.json` records that no longer hold a repository of their own are reported untouched instead of being measured through the parent, and every git harness starts passes `-c submodule.recurse=false`, so a user's `submodule.recurse=true` neither changes results nor multiplies work. The submodule list is read once per pass. On a controlled replica of a 19-submodule superproject whose submodules are all uninitialised, one `dod check --no-run` on a legacy task with a baseline per submodule fell from 272 harness-run git starts (16 in each of the 16 uninitialised directories) to 18, all in the root.
- **Check completion against this task’s work.** Unchanged staged, unstaged and untracked files present at task start no longer trigger unrelated verification, commit, push or review requirements. Overwriting inherited work blocks closure. Projects can specify a local patch, a local commit, a remote branch or a PR. Results include reasons and actual verification times. [#775](https://github.com/Danceiny/harness/pull/775) <!-- cli fix task-scoped-delivery -->
- **The Harness Orca plugin no longer updates itself in the background (Refs [#766](https://github.com/Danceiny/harness/issues/766)).** <!-- cli fix orca-plugin-auto-update -->
  Activation and `workspace.changed` no longer check for updates or run `orca plugin update`, the `automatic` default is gone, and the manifest drops its `workspace.changed` event contribution. **Check for updates** and **Update plugin** in Harness Tools run only when clicked; Orca's **Settings → Plugins** manager owns automatic plugin updates and its opt-out and soak rules.
- Mac Desktop now updates from the GitHub Release DMG and its SHA-256 file by default. Builds with a public key still require signed updates. <!-- desktop fix desktop-release-dmg -->
- **Mac Desktop can install a signed update on quit or restart immediately from the menu bar.** <!-- desktop feature desktop-signed-updates -->
- PR comparisons now show behavior by scenario. Measurements can put units beside values (120s to 45s). Keep behavior first when both appear.
- **The ChatGPT plugin and its MCP server now report the CLI release version.** Both installation guides link to the current release. <!-- cli fix chatgpt-plugin-version -->
- **Test RSI build reuse with the same Cargo environment for both builds (#439).** Host compiler flags and user configuration no longer cause a spurious rebuild in the test. <!-- test rsi-warm-environment -->
- **`harness rsi reverify` reuses a repository's own build instead of compiling the base tree cold again (Refs [#439](https://github.com/Danceiny/harness/issues/439)).** <!-- cli fix reverify-warm-build -->
  The two RSI-012 pilots copy the repository's `target/` into a scratch directory and run
  `harness rsi reverify --target-dir` against the copy; every arm still compiled `harness` from
  zero, because `build_arm` touched every exported file (the base arm included) so cargo could
  never reuse the build that was already in the copy, and `copy_build_directory` dropped the
  harness crate's own library and binary fingerprints (and harness-bridge's unit on cargo's new
  build layout). Now the base arm aligns every input cargo recorded (`debug/harness.d` and each
  unit's `out/*.d`) with the build in the target directory, clamping equal inputs to just below
  the target's outputs so a checkout whose mtimes moved still reuses; a change to a file the
  crate includes from outside `rust/` (`CHANGELOG.md`, `install.sh`, ...) differs and resets the
  harness fingerprints to force the rebuild, and the candidate arm still builds against the base
  arm's file times. The copy keeps the harness library, binary and build-script units and
  `harness-bridge`'s library (in both cargo target layouts) and still takes cargo's lock. No
  check is weakened: both arms still build a binary and compare its sha256. Two new regression
  tests hand reverify a pre-built copied target and assert the base sha is reused and an included
  outside file still triggers a rebuild.
- **A hook that runs out of time answers for itself, and a gate that could not finish refuses.** <!-- cli fix hook-timeout -->
  A tool takes a hook that is late for one that did not answer — Claude Code says that the hook "didn't
  answer in time, so it didn't check this action", and runs the action. harness keeps its own clock now:
  the budget is the timeout harness wrote into the tool's own file, every wait for a program or a lock is
  cut off at it, and a hook that is still at work when the answer is due is answered for by a second
  thread. A gate refuses what it could not weigh ("Nothing was weighed: no wire, no grant, no approval"),
  an event that gates nothing passes and says what it did not record, and every timeout is on the journal,
  where `harness doctor` shows it. `harness hook auto` (the borrowed adapter wires it with 30 s) answers
  inside that 30 s, and a clock `HARNESS_NOW` pins is a replay where a hook ends only what hangs.
  ([#518](https://github.com/Danceiny/harness/issues/518))
- **A task whose branch is merged answers for its own change, and no longer for what others merged meanwhile.** <!-- cli fix own-change-after-merge -->
  Once the default branch held the work, everything merged since the task began looked like the task's own, and it
  was asked for every check, review and rehearsal that all of that calls for. Two minutes after its pull request was
  merged, a task that had changed 5 files answered for 291. Now it answers for what its commits had over the
  default branch just before the merge, for each of its pull requests, the squashed ones included. Git's log of the
  checkout and the runs recorded for the task say which commits are its own. Where they do not, everything since the
  task began counts, as before.
  When a clean checkout only fast-forwarded from the remote default branch, `reviewed` explains why it skips review (#407).
- **Pending approvals of several repositories can be answered as one numbered list.** <!-- cli feature numbered-approval-list -->
  A trusted host reads `harness auth codex-list`: each pending request of every repository gets a number, its repository, its
  request id, the stored action and its own binding, plus the confirmation entries that are open for it and why a closed one
  is closed. A chosen option is submitted by the host alone with `harness auth codex-reply-list`; an agent session cannot run
  it. Reading the list back by its id shows each option's own state (`pending`, `approved`, `used`, `expired`), the next step,
  and the result of the original action once the tool reported it. A changed, expired or answered option is refused, so a
  stale, reordered or duplicated list approves nothing, and numbered chat replies without a list id are not bound to anything
  (→ [a numbered list](docs/authorization.md#a-numbered-list-across-repositories-561)).
- **Keep a lane reserved when its worker cannot be identified.** <!-- cli fix lane-unknown-worker -->
  If the worker's start time is missing or unreadable, the lane list explains the uncertainty.
  Stopping the lane leaves its record intact until the process can be checked or is gone.
- **Show and reclaim orphaned MCP stdio instances safely (Refs [#637](https://github.com/Danceiny/harness/issues/637)).** <!-- cli feature mcp-instance-ownership -->
  `harness resource mcp [--service <name>] [--json]` lists each live MCP stdio instance across processes with RSS/CPU, parent,
  ownership (`harness` or `external`), the evidence behind the judgement and redacted arguments; a redundant group
  says where it came from and what to do. Legitimate parallel sessions and active, shared or unknown-ownership
  processes are never killed. `harness mcp relay -- <server>` records a launch receipt and execs with stdio untouched;
  `--apply` reclaims harness-managed orphans only after the grace period (default 10m), idempotently, while
  externally managed instances stay diagnose-only. PID reuse is handled by the lease start token.
- **The session brief now asks OpenViking once and shows its hits (Refs [#260](https://github.com/Danceiny/harness/issues/260)).** <!-- cli feature brief-openviking-recall -->
  Both brief modes send one search at session start with the task's title, goal and project id, wait at most 500 ms,
  and add up to `recall_limit` hits as one `Recall:` line after the local `Remember:` line; a fact the local line
  already shows is not repeated, `recall_in_brief = false` sends nothing, and a slow or down server leaves the
  brief as it was. The OpenViking check in `harness doctor` and `harness integrate openviking` is now a round trip:
  it commits a fact with a unique `harness-probe-…` marker, searches for it and fails when the marker does not come
  back, so a healthy server that stores nothing no longer passes. Measured against a stand-in on a synthetic
  3-task sample (3/3 needed facts shown with recall, 2/3 without; 0 local repeats; a hanging server still gives a
  brief, p95 995 ms default / 546 ms trimmed); no real OpenViking server was available, so real recall quality and
  the keep-or-delete decision remain open.

- **A session working in its own temporary home points the stop gate at it (Refs [#454](https://github.com/Danceiny/harness/issues/454)).** <!-- cli fix gate-home-pointer -->
  A command run in an adopted checkout with a non-default `HARNESS_HOME` and a session writes a
  per-checkout pointer (`<repo>/.harness/local/gate-home/<session>.json`, ignored) and a binding in
  the home it names (`<engineer home>/gate-home/<checkout>/<session>.json`). The stop hook, which
  runs in the agent's long-lived process where `HARNESS_HOME` is unset, reads the home the pointer
  names when the binding agrees and it is a real engineer home that is not (or inside) the default
  `~/.harness`, the checkout, or the repository's git directory; another project's, another
  session's or a forged pointer is refused. With `HARNESS_HOME` in the hook's own environment or no
  pointer, the default behavior is unchanged; a negative answer names the home the gate read and
  why (→ [the stop gate and a session's own home](docs/configuration.md#the-stop-gate-and-a-sessions-own-home)).
- **Finish a scoped answer without taking an unrelated job.** A direct request can still advance the queue. <!-- cli fix scoped-queue -->
  Keep future observations and planning or acceptance reviews off the automatic work list.
  Task IDs in a handoff no longer count as commit citations. A retry can cite a new local check
  for the task this message already names in a sibling worktree. Each pending action can cite
  its own approval request from that task without treating the request as a grant.

- **Show the remaining queue action in the workbench.** See when to revisit a task, which record owns shared work, <!-- desktop fix queue-action -->
  and when a review is needed before sending work to an agent.

- **The Linux half of `scripts/release-local.sh` can build under a base directory other than `/tmp`, and both musl binaries were built and verified for real inside a memory-capped scope.** <!-- cli feature release-local-remote-dir -->
  `--linux-dir <dir>` (or `RELEASE_LOCAL_REMOTE_DIR`, default `/tmp`) is where the host creates its
  `release-local.XXXXXX` work directory, for hosts whose infection scans flag executables run from
  `/tmp` or whose `/tmp` is not writable; the base is created if missing and left in place, only the
  `release-local.*` directory under it is removed on exit, and paths with spaces are quoted. Both
  musl binaries (`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`) were built by
  `scripts/release-local-remote.sh` from main 0.2.19 on an Ubuntu 24.04 x86_64 host (4 CPUs) with the
  default two cargo jobs inside a `systemd-run` scope capped at 6 GB (`MemoryMax=6000M`,
  `MemorySwapMax=4G`): x86_64 took 29m 29s and aarch64 31m 42s (62 minutes together), the cgroup
  peaked at 4.14 GB (3.85 GiB) with no OOM, the x86_64 binary's version output was "harness 0.2.19", and
  `readelf -h` reports X86-64 and AArch64 for the two. The remote script now refuses to start when
  `MemAvailable` is below 4 GB plus 1 GB per cargo job: one rustc reached 3.2 GB and was
  OOM-killed on a host whose swap was full, and 4.33 GB inside a 4.3 GB cgroup cap before the final
  crate finished. Build on a spare host, not a production one, and cap the build with a cgroup
  (`MemoryMax`) on a shared host.
- **Before / After measurements are a table now.** <!-- cli feature before-after-table -->
  `harness report --pr` prints the numbers in a table, one metric a row, so that the two number columns are
  read against each other at a glance; what a reader needs beside them — how to repeat the measurement, what
  proves it, where it stops — is written under the table. `harness report lint --pr body.md` reads the table
  and checks it as it checked the list the table replaces: the fields, the unit, a gain claim that needs a
  comparable baseline, evidence a reader on another machine can open. A pull request written before the table
  keeps passing; the pull request template, the measurement guide and the playbooks say which form to write.
- **Only the registered `desktop` channel can move a task's acceptance from the app (Refs [#552](https://github.com/Danceiny/harness/issues/552)).** <!-- desktop fix accept-desktop-channel -->
  Another registered channel such as `phone` or a chat bridge is refused with exit 4 and told to run
  `harness auth channel desktop`. The checklist names that command while the channel is missing, the phone
  reads the checklist without the revision or per-item write actions, and a refusal on a closed task, a
  wrong folder or a changed tree asks the user to refresh.
- **`harness task new` and `harness task edit` say when the 200-character cap cuts a reason (#460).** <!-- cli fix reason-cut-notice -->
  `--why-important` and `--why-urgent` are kept to 200 characters by `util::one_line`, which takes the **end**, so a
  long reason loses the clause it ends with — the one naming what the work unblocks. The stored `task.json` was and is
  the cut string, and the command reported a plain success. Now, when the cap cuts, the command names the flag, the
  original length, what was kept and how many characters harness dropped from the end, and points to `--goal` for the
  full text. Reasons at or under the cap (exactly 200 included) print no notice. The cap is unchanged, the stored
  string keeps the same shape and no field is added, so old records load and round-trip as before.
- **The frontend experiment now reruns paired arms in a seeded interleaved order with memory, disk and failure accounting (Refs #534).** `experiments/layerfs-frontend/paired.py` alternates the first arm of every pair across rounds, shuffles pairs per round from `--seed`, samples host pressure every 0.5 s and the round's process-tree RSS every 1.0 s (baseline to peak, shared pages double-counted), records per-tree logical and allocated sizes plus whole-filesystem free-space change with shared-host attribution marked unknown, and classifies each arm as import failure, timeout, artifact error or other. `paired_report.py` emits only allowlisted fields and proves both orders ran; a median appears only at five successful samples or more. A 2026-12-30 run (seed 5334, 2 rounds x 3 pairs, Mac and Linux, all 12 arm runs ok per host) is recorded in `mac-paired.json` and `linux-paired.json`; no speedup, percentile or saving is claimed.

- **CONTRIBUTING no longer tells the tagger to fold entries into the dated section.** <!-- docs fix contributing-fold-guidance -->
  #440 had added a rule to fold work that lands between the release commit and the tag into the dated
  section, re-dating it at tag time and marking the heading with `<!-- refolded N -->`;
  `nothing_was_added_to_the_newest_release_after_it_was_dated` rejects exactly that. Both languages now
  say what the test holds: entries after the release commit stay under `[Unreleased]` for the next
  version, the dated section is what the release commit carried, and changing the heading string does
  not get past the check.

- **A session is told when the `harness` on its `PATH` is older than the checkout it works in (Refs [#456](https://github.com/Danceiny/harness/issues/456)).** <!-- cli feature stale-binary-notice -->
  The session brief adds one line: both versions, and the headlines of what the checkout's `CHANGELOG.md` says was merged since, so a session does not report an old binary's behaviour as current. The comparison is offline (`rust/Cargo.toml` against `harness version`), silent when there is no harness checkout, no harness on `PATH`, or the versions are equal or `PATH`'s is newer. `harness doctor` names the binary on `PATH`, its version and whether it came from a release tag or a build.

- **Two runs that differed only in a script's inner argv are no longer sealed as one check going both ways.** <!-- evidence inner-argv-458 -->
  `harness prove -- sh scratch/red-then-green.sh` recorded the outer command, commit and clean tree, and
  nothing of what the script ran inside it — so a run with `cargo test -q` (which suppresses the per-test
  lines a by-name quote needs) and one without looked identical, and `harness upkeep` reported them as one
  check that passed and failed on the same commit. A record now carries `argv`: the exact word list of
  every command its shell line, make target, package script or script runs, read whether the script lives
  inside the repository or outside it. `harness evidence show` prints them as `argv:` / `argv[n]:` lines
  and `--json` exposes the field; `upkeep` compares it, so runs differing only there are distinguishable.
  A plain command stores no `argv` key, and an older record reads as before. A by-name quote that is not
  found in a passing run whose inner argv has `-q` / `--quiet` / `--silent` now says that flag can hide
  the per-test lines — and still refuses the quote; the check is not loosened. (#458)
- **A lease or job records the full task ID.** <!-- cli fix resource-task-id -->
  `harness lease add --task` and `harness resource run --task` now resolve abbreviations before registering a
  lease or starting a job. A missing or ambiguous task is refused. This keeps the lease visible to the completion
  check and charges jobs to the right task budget.
- **The test gate clears each part’s scratch files even on failure.** <!-- test gate-part-scratch -->
  Each part has a private temporary directory inside its own run. Cleanup leaves other runs alone.

- **Cite a past merge in an answer without opening a delivery task.** <!-- cli fix question-merge-citation -->
  When a question has no task, a linked GitHub PR status can stand on its own.
  Claiming you performed a merge still requires evidence.

- **Check the right session when two tasks share a checkout.** Unchanged files that were untracked at task creation no longer trigger the build by themselves. Staging or editing them brings checks back. <!-- cli fix task-session-isolation -->

- **Refresh pending merge requests against GitHub when listing approvals or opening a brief.** A matching external merge retires the request without recording human consent. Failed lookups leave it pending. <!-- cli fix external-merge-refresh -->

- **The LayerFS experiment now covers backend process exit and lost contact, refused cleanup, an unrecoverable-write list and lease renewal (Refs [#536](https://github.com/Danceiny/harness/issues/536)).** `experiments/layerfs-frontend/crash.py` SIGSTOPs the daemon (mount still listed, nothing answers) and SIGKILLs it (the process exits) on real LayerFS 2.0.1 host mounts: outside-mount ownership records are cross-checked against the mount table, backend workspace list and branch head; writes and cleanup are refused and the workspace kept when ownership cannot be confirmed; durable commits stay readable from the Store; uncommitted tails are listed by relative path as unrecoverable rather than silently lost; mount probes always run in a separate child process with a timeout and no fault path scans a mount point recursively. The lease book (the experiment equivalent of `harness lease`) renews at half-life with sibling leases and content unchanged, releases an expired clean lease and keeps an expired dirty lease with the reason recorded. One run per host on Mac and Linux; sanitized records are `mac-crash.json` and `linux-crash.json`; product `harness lease` is unchanged and no product integration or speedup is claimed.

## [0.2.20] - 2026-12-30
- **Check feature settings with `harness doctor --features` (Refs #692).** <!-- cli feature doctor-features -->
  The installed CLI reports effective project and engineer settings in JSON, without message bodies. The ordinary doctor still checks host wiring.
- **Personal corrections and recovered checks become local candidates by default (Refs #692).** <!-- cli feature feedback-candidates-default -->
  The next brief distinguishes unconfirmed candidates. A repeated correction can become a local memory without calling a remote backend. An explicit opt-out also applies to MCP.
- **Project briefs suggest planning when a decision affects later work (Refs #692).** <!-- cli feature planning-guidance-default -->
  The guidance is on by default. Independent review still depends on registering a plan. Disabling suggestions preserves existing reviews.
- **Look back at allowed actions without enabling an audit in advance (Refs #692).** <!-- cli feature tool-audit-default -->
  Initialized projects keep 30 days or 5 MB by default. Entries omit command arguments and output. Existing exclusions and authorization decisions stand.
- **New session snapshots use verified gzip when it saves space (Refs #692).** <!-- cli feature snapshot-compression-default -->
  The original host file and existing archives stay untouched. Set HARNESS_ARCHIVE_TRANSCRIPTS=0 to keep future snapshots plain.
- **Local question memory starts on the next prompt in an initialized project (Refs #692).** <!-- cli feature local-question-default -->
  Fresh installations and upgrades without a managed client use the same local default. A pause survives reinstall. An inbox configured to discard bodies also disables capture.
- **Read exact local originals independently of inbox truncation (Refs #692).** <!-- cli feature private-question-originals -->
  Private snapshots keep authors, revisions and original wording in a sealed archive scoped to one checkout. Reading raw text requires a human terminal. Personal archives stay local.
- **Set a lifetime for originals or withdraw one source (Refs #692).** <!-- cli feature question-source-retention -->
  A local retention window expires old sources during processing. Withdrawal also invalidates advice and prevents redelivery, even while capture is paused. The default keeps originals until withdrawal.
- **Claude Code captures structured responses on install and refresh (Refs #692).** <!-- cli fix structured-answer-install -->
  Both question tools share a single installed route. A stable tool use ID prevents retries from counting a selection or a typed answer twice.
- **New sessions can suggest a check that recurs across decisions (Refs #692).** <!-- cli feature local-question-replay -->
  A later decision must independently repeat a pattern from earlier decisions. A short, fixed reminder expires after 30 days without new questions. Replay calls no model.
- **Recover pending originals after an interruption (Refs #692).** <!-- cli feature sealed-queue-recovery -->
  Hooks coalesce local worker launches. A batch verifies the archive receipt before removing a queued copy and rotates past damaged records for later recovery.
- **Managed delivery and verified publication inherit active grants (Refs #692).** <!-- cli feature managed-worker-defaults -->
  Omitted worker switches default on. Explicit false values, host capture lists, role checks and independent publication gates still apply. An invalid managed client stops capture.
- **Inspect the active policy and outstanding work without revealing originals (Refs #692).** <!-- cli feature effective-distill-status -->
  The status command identifies local, managed and paused modes. It distinguishes a pending queue under an old client from work the current grant may deliver.
- **`HARNESS_GOLDEN_JOBS` names the count outright, and the ceiling of 8 holds only for the other two sources (Refs #14).** <!-- cli fix golden-jobs-names-the-count -->
  A host's `HARNESS_RESOURCE_JOBS` budget and the machine's cores are each held to 8, because past that each
  extra worker buys less than the seat it copies costs; `HARNESS_GOLDEN_JOBS` is the number itself and nothing
  caps it. The note under 0.2.17 read as though the ceiling held all three sources. It held two.
- **The same-binary refusal reads the corpus's case ids, and replays none of them to tell two contradictions apart (Refs #14).** <!-- cli feature same-binary-reject-reads-the-corpus -->
  A candidate that compiles to the base's own bytes cannot change a recorded case, so a declared expected case
  change is a contradiction either way — but the two kinds differ, and the corpus is in hand to tell them apart.
  The refusal now reads the case files: an id the corpus holds is reported as declared and unchanged, an id it
  does not hold as unknown, and the reason names which is which. `total` and `same` stay at zero on that path,
  because no case ran, and the reason says which counts mean something rather than leaving a reader to divide
  them out. Where the files cannot be read, nothing is claimed about any id. The scratch root is settled once
  for the whole run as well, the probe included, so neither a probe nor a sweep of `/tmp` sits on a per-world path.

## [0.2.19] - 2026-12-30 <!-- refolded 2 -->
- **Keep Harness's own process name stable on macOS.** <!-- cli fix macos-self-process-name -->
  A second read now identifies the same running CLI even if the system returns a shortened name.

- **Install the matching CLI for the Orca workbench.** <!-- cli fix orca-private-cli-version -->
  The plugin checks the private CLI version at installation and leaves the global CLI and agent settings intact.

- **Share scoped project relations with selected peers and route work to a designated receiver.** <!-- cli feature project-relations -->
  Checkpoints pick up leads. Two sources can share one repair and track their waiting steps separately.

- **Share execution and preserve separate acceptance.** Opt in with `harness govern enable`. <!-- cli feature task-governance -->
  [Local governance](docs/governance.md) indexes past sessions in batches, records missed requests outside the queue
  and keeps summaries and reusable methods tied to their sources. Inspect and undo individual decisions.
  Expired evidence requires a separate, revision-bound decision before deletion.

- **Review local governance in the workbench.** See why tasks were grouped, undo a decision, inspect evidence <!-- desktop feature governance-workbench -->
  retention or deliberately move a historical request into the queue. Desktop and Orca use the same local records.

- **A worktree made earlier in the same second as your last message is no longer taken for the session's.** <!-- cli fix worktree-same-second -->
  The time of that message was kept to the second, so a worktree made just before it, in that same second, read as
  made after it and was removed when the session ended. harness now keeps that moment as precisely as the file
  system writes times.
- **An answer typed alone in Orca counts, though Orca writes its own context in front of it (Refs [#404](https://github.com/Danceiny/harness/issues/404)).** <!-- cli fix orca-context-answer -->
  Both fixes for #404 read a client's context as whole blocks with a tag (`<environment_context>…</environment_context>`).
  Orca marks its own lines with `[Orca: ` and quotes everything else — an item's title, a pull request's, a memory
  note, a file — between a line of `<` and a line of `>` of the same width. None of that is a block, so a lone
  `approve R-…` behind it was refused as "not a message of its own", and the owner's own answer to
  `R-20261229-12630c` did not count on 2026-12-29. Orca's context is now read as the client's: its own lines, the
  blocks that hang from them, and nothing else. Only the notes harness knows are read so: Orca marks a teammate's
  message the same way, and that line, like any line not listed, refuses the answer. A block is wider than the
  longest run of `>` in what it quotes, so
  quoted text cannot close its own block and write an answer outside it. The answer is still the whole last line,
  with a blank line in front of it, and a word of the human's own beside it still refuses. Orca's own lines read
  as a project rule ("Check it there before acting, and read a PR's state and checks"), which held back the filing
  of an answer after it had been decided and lost the note saying so; an answer the hook read is now filed as the
  decision it is, and the agent is not sent looking for a rule. The message of that day, as the session transcript
  holds it, is one test; forged answers quoted in every position of a block are another.
- **A worker started from the Claude desktop app is no longer taken for part of your session.** <!-- cli fix worker-apart-from-session -->
  `harness delegate` and `harness drive` handed `claude` every variable the app had set for the session at hand: its
  id, its inbox token, your account, the app's own switches. Told that it ran in the app, `claude` ignored the
  endpoint in your settings and sent your token to the app's, which refuses it. Those variables now stay behind, and
  what you set yourself is still passed on (→ [delegation](docs/concepts.md#model-tiers-delegation-and-driving)). Lanes,
  which dropped only four of them, and `harness session distill` go by the same list. The session's
  `CLAUDE_CODE_EFFORT_LEVEL` no longer decides how hard a worker thinks either.

- **harness no longer writes into your own `CLAUDE_ENV_FILE` script.** <!-- cli fix env-file-is-yours -->
  Under that name Claude Code gives harness's hook a file of the session, for `export HARNESS_SESSION=…`. In another
  agent tool, Codex say, it is the script you exported yourself, and harness added that line to it at the start of every
  session. Now it writes to a file of the session only. You can delete the lines it left in your script: the sessions
  they name are over.

- **What past sessions are worth remembering.** `harness session distill` has the scribe's model read digests of them <!-- cli feature session-distill -->
  and propose lessons and memories; `harness session keep` is where you decide. It sends what you said and how each
  turn ended, never the transcript, without what looks like a secret, and only after your yes, which is for that very
  text. A proposal has to quote its session, or it is dropped. `harness session show <id> --digest` prints what would
  go out (→ [past sessions](docs/sessions.md#what-they-are-worth-remembering)).

- **A past session becomes a task.** `harness task new "<title>" --from-session <id>` starts one from work an old <!-- cli feature task-from-session -->
  session left behind: the handoff names the session, and without `--goal` its first request is the goal, with what
  looks like a secret taken out. `harness session show` prints the command, `-C` included when the session belongs to
  another repository (→ [past sessions](docs/sessions.md#making-a-task-of-one)).

- **What you did before harness, under harness.** `harness session import` finds the sessions that ten agent tools <!-- cli feature session-import -->
  keep on this machine (Claude Code, Codex, Qoder, Trae CLI, WorkBuddy, Cursor, dsh, ZCode, Grok Build, Hermes),
  places each with its repository and links its transcript, which is then still there when the tool has deleted its
  own. `harness session list` finds one, `harness session show` says how to go on with it, `harness session forget`
  drops it. The installer counts them and names the command: nothing comes in by itself, and nothing is sent.
  `harness gc` now keeps a session's record as long as its transcript, where it used to delete it after 30 days, and
  `harness gc --all` covers every project. The space it says it gave back no longer counts a file that another link
  still holds, such as a transcript its tool has not deleted (→ [past sessions](docs/sessions.md)).

- **A session no longer lays claim to a worktree or a container you made yourself.** After a `git worktree add` or a <!-- cli fix only-what-the-command-made -->
  `docker compose up -d` harness registers what the command made and removes it when the session ends. It took all that
  was made since the session began for the session's own. A worktree or a container you had made yourself went with the
  session when its command found it there, and one taken up again after weeks could claim what somebody made in between.
  Now only what was made while the command ran counts, and no worktree when git says that it made none
  (→ [leases and reclamation](docs/concepts.md#leases-and-reclamation)).

- **Five waits in the team test now say what they last saw when they give up.** <!-- test team-waits-say-what-they-saw -->
  Three tests in `rust/tests/team.rs` time out at the same helper — `a_named_service_is_reached_by_named_members_only`
  waiting for the roster, `asks_and_replies_cross_machines_even_without_the_server` waiting for the reply, and
  the announcement waits of `progress_announcements_and_messages_reach_the_team`. Each said only `waited for
  <the thing>`, and by the time anyone reads that, the sandbox it was watching is gone, so every one of those
  reds was unusable. A second helper, `until_seen`, reports the state it last read. Probed both ways on the
  roster wait with a condition that cannot pass: before, `waited for the roster`; after, `waited for the
  roster. last saw: ""`. `unit tests: 2177 of 2177; parts: 126, 0 failed`.
  - *This is not claiming* that anything is fixed. No race is diagnosed here and none is closed; the rate is
    what it was. This only makes the next red worth reading.
  - *This is not claiming* that the family is understood. On this machine the whole file was red once in 40
    runs before this change and not once in 45 runs after it, which at that rate says nothing either way:
    45 clean runs are ordinary when roughly one run in 40 fails.
  - *This is not claiming* the other sixteen waits in the file. They still say only what they waited for, and
    converting one costs a reader nothing until it fails, so they are left until one does.
- **An experiment that installs harness now moves `HOME` as well as `HARNESS_HOME`, and the
  installer's own test is held to it.** `HARNESS_HOME` moves the engineer home and nothing else: the
  agent tools are wired under `HOME`, so an install with `HARNESS_HOME` alone writes the real
  `~/.claude` — eight hooks, a skill and a `CLAUDE.md` section — and harness then refuses to take
  itself back out, which is the human's to do. `AGENTS.md` prescribed `HARNESS_HOME` alone, and a
  session that followed it landed in exactly that and could not undo it.
- **`tests/release-local.sh` reads only its own stub variables, so the gate's `verify` job passes on a runner.** <!-- test release-local-ignores-the-runner -->
  The fixture's `source_job` fell back to the ambient `GITHUB_REF`, `GITHUB_REF_TYPE`, `GITHUB_REF_NAME`
  and `GITHUB_SHA`, which GitHub sets on every job. On a runner the extracted `source` job then ran against
  the runner's real commit and ref inside a sandbox repository that holds neither: `fatal: Not a valid object
  name <sha>^{commit}`, and the job's fail-fast never named the workflow file the test waits for. The
  overrides are now `STUB_REF`, `STUB_REF_TYPE`, `STUB_REF_NAME` and `STUB_SHA`, read from nowhere else.
  - *This is not claiming* the test was wrong about the product. `release.yml` is untouched; what changed is
    which environment the fixture lets in.
  - *This is not claiming* it is the only red on `main`. It is the one that makes `verify (Linux)` exit 1
    on `main` and on every branch taken from it.
- **Install Harness Desktop v0.0.1 on Mac.** <!-- desktop feature desktop-release-channel -->
  Apple silicon and Intel disk images include the CLI and ship with SHA-256 checksums. Desktop has its own version.
- **Use the standalone workbench in Orca.** <!-- desktop feature orca-desk -->
  Open Harness to see what needs you, expand project progress, inspect evidence and work with your team.
  The plugin talks directly to the CLI. Harness Tools can install a private CLI without changing global settings.
- **`make verify`'s `fmt` part was red on `main`**, naming `rust/tests/distribution.rs`, which is not
  in `scripts/fmt-debt.txt` and had 44 lines of differences. It is formatted now, with the one
  command the part's own message prescribes.
- Codex approval prompts now point to `/hooks` when the installed prompt hook has no enabled trust record at its current position. Registered forms remain available.
- **A contract hold told the human only how to approve it once.** The message named
  `approve <ID:R> once` and nothing else, although the chat answer takes `always` too
  (`auth::MODES`). A weakened contract stops every task in the checkout, so the one answer it
  advertised was the one that has to be given again; it now offers both.
- **Releases build and publish from a Mac and one Linux host, without waiting for GitHub-hosted runners.** <!-- cli feature release-local -->
  `scripts/release-local.sh <commit>` runs the checks of the workflow's `what is released` job (full id,
  on `main`, `v<Cargo version>` untagged, `check-patch.py`, the distribution test), builds both macOS
  binaries on the Mac (arm64 natively; x86_64 cross-compiled with the `x86_64-apple-darwin` rust-std in
  a temporary sysroot and started under Rosetta; `lipo` and `codesign --verify --strict` checked) and both
  musl Linux binaries over ssh on the host named by `--linux-host` or `$RELEASE_LINUX_HOST` (in a
  `/tmp/release-local.*` directory removed on exit), packs the same archives, `.sha256` files and
  `SHA256SUMS` as `release.yml`, and unless `--no-publish` or `--dry-run`, makes the same release commit
  with `scripts/release-tag.sh`, pushes the tag with the maintainer's credentials, and creates the
  release with `scripts/release-publish.sh`, the previous-version notes logic shared with the workflow.
  A verified archive in the work directory is reused. `release.yml`'s `what is released` now fails at
  once when `.github/workflows` differs between the dispatched commit and `origin/main` (the workflow
  token's tag push would be refused without `workflows` permission) and names `main`'s id and this
  script as the two ways forward; its `release` job calls the shared scripts, and a tag push whose
  release already exists builds nothing.
- **Pilot for learning from verbatim questions.** <!-- cli feature question-distillation-pilot -->
  The opt-in [pilot](docs/question-distillation/pilot.md) preserves distinct questions and their
  decision context. It tests an evidence coverage check against independent cases, publishes
  advice under separate grants and retires dependent versions on withdrawal. Capture defaults to off.
- **Design for learning from user questions.** <!-- docs question-distillation -->
  The [proposal](docs/question-distillation/README.md) covers verbatim questions and their decision
  chains, access and withdrawal, asynchronous updates to knowledge, memory and skills, and offline
  evaluation against the team. It includes 14 acceptance scenarios. Runtime behavior is unchanged.
- **The memory test now has the shell say how much it ended up holding.** <!-- test memory-test-says-what-the-shell-holds -->
  `a_shortage_of_memory_names_the_task_whose_processes_hold_the_most` was red on the macOS runner of the
  merge of #644: the shell that is meant to hold about 21 MB was measured at 1,101,824 bytes, with
  `unmeasured: false`, and the failure said only the reading. Two very different faults have that shape —
  the shell never held the data, or the meter under-reports — and the message could not tell them apart.
  The shell now prints the length of what it holds, the test reads that line before it measures, and it
  fails there with that length if the shell is holding nothing. The reading's own failure quotes the length
  too. On this Linux machine the same shell holds 21,950,464 bytes over three runs, so the premise is sound
  here. Probed both ways: with a shell told to hold nothing, `the shell holds 0 bytes, so there is nothing
  to measure`; restored, green. `unit tests: 2137 of 2137; parts: 125, 0 failed`.
  - *This is not claiming* that the macOS failure is fixed, or that its cause is known. Nothing in the
    measurement changed. This only makes the next macOS red say which half of the test is at fault.
  - *This is not claiming* that the macOS reading was wrong. It may be right about a shell that held nothing.
    That is the question the new line answers, and it cannot be answered from this machine.
- **On an Intel Mac, the memory a process holds is no longer undercounted.** <!-- cli fix intel-mac-memory -->
  With macOS 15 on Intel, the footprint the system reports left out memory that only one process still maps,
  such as a shell's large variable: 20 MB of it read as under 1 MB. `harness gc` and the notice about a
  shortage of memory now count it.
- **The guard for a repository built outside the serial lock only covered one of the two builders.**
  `util`'s own test fixtures run `git` through a helper of their own, so they bypassed it, and four
  cases read `git` off the process-wide `PATH` without holding the lock — where another case puts a
  `git` that never answers. The helper now requires the lock and no longer throws away git's status,
  and the four cases take it (#638, #645).
- **A force-push guard that read a silent git as an unprotected branch now protects it.** `is_protected`
  asked git for the remote's default branch through `Context::git`, which turns "git did not answer in
  time" into an empty answer — and an empty answer reads as "not the default branch". So on a repository
  whose default branch the engineer does not list, `trunk` or `develop`, a named `git push --force origin
  trunk` went through without a word whenever git took more than three seconds. The guard now reads
  `Context::answer`, whose own documentation says a timeout means nothing is known, and protects the branch
  until git answers. A bare force push was already stopped under the same silence; a named one is no safer.
  Probed both ways: red with the old reading, green with this one. `unit tests: 2132 of 2132; parts: 124, 0 failed`.
  - *This is not claiming* the rest of `Context::git` is sound. Every other caller still reads a timeout as
    an empty answer, and each is its own question; only the force-push guard is changed here.
  - *This is not claiming* that a slow git is now harmless. The guard asks more often while git is slow,
    which is the direction an irreversible action should fail in, and that is the trade.
- Registered Codex hosts can present complete intercepted commands. Approval prompts prefer the current client and explain malformed chat replies and retry deadlines.
- **`harness --help` left out `desktop-team`, and two new test files cleared the environment without
  handing the patience on.** Both were red on `main`: `docs` held the overview to the command line
  and `gate_git_config` holds every test that calls `.env_clear()` to also set `HARNESS_PATIENCE`.
  The overview now lists the desktop entry point among the bridges, beside `hook`, and the two files
  hand the patience on.
- **`harness brief` no longer reads every file of every leased folder.** <!-- cli fix brief-does-not-size-leases -->
  It says how many leases have expired, and to know that it added up the size of everything each lease holds.
  Every session starts with a brief. On a busy Mac one leased checkout of 3,823 files made it 20 seconds instead
  of half a second. The check of what a task still holds did the same, and so did `harness gc` and `harness
  doctor` for leases that are not due. A size is added up only where it is shown now.

- **A gate that has died no longer holds its place slot because another program was given its pid.** <!-- cli fix slot-of-a-reused-pid -->
  The slots knew a holder by its number alone. On one machine a gate that was gone for two days still held one of two
  slots: the number had gone to a desktop program, and every other gate of that repository shared what was left. A
  holder now writes down when it and its gate started, and one with the number and another start is somebody else.
  What an older harness wrote needs no repair by hand: a process that started after the slot was taken did not take it,
  and a process group with the number of its gate counts for one day after that. The line for `harness resource run`
  had the same fault, and worse: a job that was killed while it waited could stand ahead of every later job on the
  machine for as long as another program had its number. So had the claim on a check that is running, up to its
  timeout. Where the system does not say when a process started, the number still decides. A gate that runs on after
  its harness was killed keeps its slot, as before. New is that a harness which such a gate starts runs under that
  slot. It used to wait for the slot that its own gate held, or to take a second one.

- **A worktree that holds a new file is kept, also where git is set not to show new files.** <!-- cli fix untracked-files-hold-a-worktree -->
  With `status.showUntrackedFiles = no` in the user's git configuration, `git status` calls a worktree clean that
  holds a file nobody has added. So the end of a session, `harness gc` and `harness lease release` removed the
  worktree and the file with it, and `git worktree remove` did not object. New files now hold it whatever git is
  set to show. The release also says again how many ignored paths went with a worktree, which that setting hid.

- **A test repository built outside the serial lock now says so.** Three of the four cases today
  that were quick and steady alone and red in company had one shape: a case holding the lock
  changes something process-wide — `PATH` above all — while a case that takes no lock reads it.
  `testutil::repository` now requires the lock. Every caller already took it, so nothing changed
  for them; the next one fails at once, in its own words, instead of once in four runs as
  something else.
- **A write that has begun is finished when an agent tool ends a hook, and the leases held no longer make hooks late (H3).**
  One home had 22 files under temporary names such as `.leases.json.6720227d.61925.tmp`, nearly all of them complete: the
  write was cut off before the file got its name, so the change in it was not made. Ten were lease books, each with one
  registration that was lost; a later hook made up for seven. Agent tools end a hook that runs over its time limit, and the
  hooks did, because they started one `ps` for each lease: with 150 leases, the hook after a command run in the background
  took 28 to 43 seconds on a busy Mac and has ten. They ask once for all now. SIGTERM, SIGINT and SIGHUP wait until
  the file has its name and, for a lease, until the journal has the line about it. When `ps` does not answer, as on
  macOS in the sandbox Codex runs commands in, harness says that it cannot tell and keeps the lease; that used to read
  as "the process is gone", and the lease of one that still ran could be dropped. SIGKILL still leaves the file, and
  Codex sends it at once: `harness gc` deletes such files when their process is gone and they are over an hour old.
  `harness gc --auto` does not (→ [concepts](docs/concepts.md#leases-and-reclamation)).
- **A started task can go to the checkout its work is in.** <!-- cli feature task-move-checkout -->
  A task made in the main checkout and worked on in a worktree was held to everything others merged meanwhile and
  left uncommitted there: more than two thousand files in one case, and it could not close. `harness task move --here`,
  run in the worktree, has it checked there, from the commit where its branch left the default branch. It is no way
  around a check. It goes only to a checkout of the same repository and takes no commit from anybody. What the task was
  measured from stays on its record. Files and commits that may be its own and no longer count are named, and take a
  reason (`--why`). The handoff, `harness dod check` and `harness done` show the move. `harness task focus`,
  `harness dod check` and a refused stop now say when a task is checked in another checkout than yours
  ([how it works](docs/concepts.md#task)).

## [0.2.18] - 2026-12-29 <!-- refolded 5 -->
- **An audit hold could not be lifted by rechecking.** `held(recheck)` builds the fresh audit's id
  from the day, the process and `util::now().timestamp_micros()` — but `util::now` is truncated to
  whole seconds everywhere in harness, so two rechecks in the same second carried the same id, the
  second was taken for the first and ran no check, and the hold stayed. With `HARNESS_NOW` pinned,
  only the first recheck of a run ever ran. A count now tells them apart
  ([#640](https://github.com/Danceiny/harness/issues/640)).
- **Turning off `harness team publish` now always withdraws your progress summary.** <!-- cli fix team-withdrawal-stays -->
  A summary the team listener was preparing could replace the withdrawal in the outbox, and a summary
  delivered late could bring it back. Preparing and withdrawing now take turns, and each receiver keeps the latest.
- **Two tests of the gate no longer fail on what the machine does beside them.** The memory test held
  20 MB of one repeated character and was measured at 1 to 8 MB on the macOS runner; it now holds
  random bytes. The push tests made their repository before they held the environment, where another
  test's stand-in for git could leave it unmade.
- **A tripwire fixture was built while another case owned the process's `PATH`.** `make verify` was
  red on `main`, in 3 of 4 full runs: the force-push tripwire did not fire for the default branch,
  because the repository the fixture handed back had no `.git`. One case puts a `git` that never
  answers first on `PATH`, holding the serial lock; `fixture()` ran `git init` before taking that
  lock, met that `git`, waited out the timeout, and the status was thrown away. The fixture now
  builds the repository under the lock, and `testutil::repository` no longer discards git's status.
- **The team test that read a summary it had just stamped now waits for the stamp to stick, and both of
  its waits say what they saw.** `progress_announcements_and_messages_reach_the_team` is red about once in
  three or four rounds when the file's seven tests run together, which is how the gate runs them; alone it
  passes every time. There are two separate races behind that, and this change settles one of them.
  - *The stale step, fixed here.* Stopping a member does not unsend what it published a moment earlier: a
    summary still in flight lands in the reader's home after the test edits `summaries/cy.json`, restores a
    fresh `generated_at`, and the next line reads a summary that is not stale. The step now writes the
    stamp until the read agrees. What is asserted is unchanged: a summary stamped 2020 is reported stale.
  - *The withdrawal step, not fixed here.* After `team publish off`, the reader is expected to be left with
    two sources. In about one round in eight it keeps three, and the third does not go away: the withdrawn
    member's `bob.json` was still there, with its original `generated_at`, for the whole wait. That wait now
    reports what it last read instead of only `waited for the withdrawal`. On the gate's real budget it
    costs ten minutes before it goes red.
  - *This is not claiming* a product defect in the first case: delivering a summary published before the
    sender stopped is correct, and the race belonged to the test. The second case looks like one — a
    withdrawal that leaves the summary in place — but it is reported, not diagnosed.
  - *This is not claiming* that either race is new. On the file as `origin/main` has it, with the hang
    budget cut to 25 seconds so a hang names itself, 24 rounds gave 17 green, 4 red on the stale assertion
    and 3 red on the withdrawal. The gate on this branch: `unit tests: 2093 of 2093; parts: 118, 0 failed`.

- **The golden case for the coding playbook was not re-recorded when a line was added to it.**
  `make verify` was red on `main`: `report/playbook-show` records what `harness playbook coding`
  prints, and the anti-pattern line about `| tail` changed it. The line reached `main` without a
  gate, swept into an unrelated commit from an uncommitted working tree.
- **An entry the v0.2.18 release did not carry stood inside its dated section.** The branch that
  added it was open across the release, and the merge put its unreleased entry into
  `## [0.2.18] - 2026-12-29`, where it read as something that version shipped. `make verify` was red
  on `main` for it. Moved back to `[Unreleased]`, where the work is.
- **Keep one [plan](docs/planning.md) per complex task ([#611](https://github.com/Danceiny/harness/issues/611)).** A new host sees the current decisions and checks. A changed rule retires the review. Progress alone preserves it. Project guidance is opt-in.
- **The coding playbook names the pipe that hides what matters.** In one day it cost three separate
  things: a merge whose output was read through `| tail -3`, so a second conflicted file went unseen
  and its markers were committed; `harness prove` sealing `exit 7 | tail` as a pass, because a
  pipeline exits with its last stage's status ([#472](https://github.com/Danceiny/harness/issues/472));
  and a gate run piped to `tail` that ended 0 while a part had failed.
- **An unfinished merge, committed, is caught by the gate.** A release branch for v0.2.18 was opened
  carrying `<<<<<<< HEAD` and `>>>>>>> origin/main` in `CHANGELOG.md`, committed and pushed. The
  three release-conflict checks read the file's structure -- sections, headings, which entries a
  dated section holds -- and a conflict block is none of those, so all three passed it. The gate now
  sweeps every tracked file for the two angled markers, which never mean anything else. `=======` is
  deliberately not looked for: a line of equals signs is how Markdown underlines a heading.
- **A failing command behind a pipe was sealed as a run that passed.** `harness prove -- sh -c 'exit
  7'` sealed `FAIL(7)`; the same failure as `exit 7 | tail` sealed `PASS`, because a pipeline exits
  with its last stage's status by POSIX rule. The verdict is unchanged -- the record now says where
  the 0 came from: `meta.json` carries `pipeline` and the one-line receipt reads
  `PASS(last of pipe)`. Read from the command's text, never from the machine: asking the shell for
  `pipefail` would be a no-op on dash, which is `/bin/sh` on Debian and Ubuntu, and reaching for
  bash would make the sealed verdict differ between two machines running the same command (#472).
- **The testing playbook names the refusal that proves nothing.** A test that takes "the command failed" as
  "the command refused for the reason I meant" passes just as happily on a refusal about something else: a
  test of mine accepted an exit code that came from `CLAUDECODE` being set, which says nothing about the
  roster it was named for. The playbook's anti-patterns now carry `A refusal counted as the expected one →
  assert the reason it gives, not that it failed`, beside its twin about an empty result read as proof of
  absence. The page stays inside its 6000-byte budget, shown both ways: the longer wording I first wrote put
  it at 6058 and `docs` went to 36 passed, 1 failed; at 5998 it is 37 passed, 0 failed. The gate: `unit tests: 2061 of 2061; parts: 117, 0 failed`.
  - *This is not claiming* that a line was added for free. The page was at 5998 of 6000, so one line had to
    go, and it is quoted verbatim in the pull request: `Weakening an assertion, adding a retry or a skip to
    pass → fix the cause or report red`, whose rule is stated twice more on the same page, in step 8 and in
    the checks.
- **A lease whose cleanup command fails is given back once there is nothing left to give.** `harness
  lease add --cleanup …` runs that command on release and, until now, nothing else: if the command
  failed the lease stayed held until it expired, even for a directory that was already gone. A gate
  worktree registered this way and then removed by hand left `gc` printing `KEPT worktree …: cleanup
  … failed` and reclaiming nothing, beside a listing that already said `gone`. On a `path` or a
  `worktree` lease, a failed cleanup is now followed by one question — is it still there? — and the
  lease is released if it is not, saying so: `cleanup command failed, and nothing is there to give
  back`. Probed both ways: red with the fallback switched off, green with it, and a lease whose
  directory is still there is still refused in the same test. `unit tests: 2062 of 2062; parts: 117, 0 failed`.
  - *This is not claiming* anything for a process or a container lease: whether one of those is gone
    is not a question the filesystem settles, and neither kind is touched. Nor does harness delete
    what the cleanup command was meant to deal with: while the path is there, a failed command still
    holds the lease.
- **Naming the file you are touching does not stop someone merging your pull request while you gate
  it.** A session had named `rust/tests/team.rs` and was running the gate on its own pull request for
  it when another merged that pull request, spending the first session's remaining six minutes on a
  question already settled. The convention added yesterday now asks for the pull request's number
  alongside the file, and leaves another session's named pull request to its author.
- **The golden normalizer wrote the checkout's parent as `<REPO>`, so the gate's result depended on
  where the checkout sat on disk.** `support::repo_dir` took two steps up from `CARGO_MANIFEST_DIR`,
  which is `<checkout>/rust`, so one step was the checkout and the second was the directory holding
  it. From `/home/user/harness` that is `/home/user`, which never appears in a case's output and cost
  nothing. From a checkout at `/tmp/<name>` it is `/tmp`, and the leases cases name literal paths
  under `$ROOT/tmp`: `<ROOT>/tmp/wt` normalized to `<ROOT><REPO>/wt` and five of the eighteen failed,
  on `main`. Found by a session that put its gate worktree there, on the advice added here yesterday
  to give the gate a worktree of its own. Probed both ways: at `/home/user/harness` 13 of 13 before
  and after, at `/tmp/g1` 13 of 18 before and 13 of 13 after.
  - *This is not claiming* that `<REPO>` was unused before. It was bound to a directory no case
    names, so nothing noticed until a checkout's parent was a directory a case does name.
- **The first gate run in a fresh worktree is a build, and timing against it invents a win.** The
  rule added here to run the gate in a worktree of its own creates the trap: that first run builds
  before any part starts, a cost the wall clock carries and no part's duration shows. Measured on
  2026-12-29 on four cores: 349s with 104s of it build, then 263s, 256s and 261s with 10s. A
  reordering of the gate's parts measured against that first run looked like 93s, 27%; measured
  against the second it does nothing, because the gate already packs at 96% of a perfect split. The
  reordering was not opened as a pull request. `CONTRIBUTING.md` now says to time from the second run.
- Release notes now check the comparison against the preceding published version before publication. This prevents earlier pull requests from appearing again.
- **When to inform and when to control, written down, with what was measured.** <!-- cli feature inform-or-control -->
  [A page](docs/context.md) says which steps keep an approval (those that cannot be undone, or reach others at once),
  which are judged by their result, what to do with the approvals there are, what to tell whoever does the rest, and
  how to see that it was enough. `harness playbook context` is the one-page form an agent loads. Two experiments on
  one owner's real decisions settled what went in. A page of project background gained 0.9 points (CTX-01; 90%
  interval −9.3 to +12.0), the list of what the owner had decided before 5.0 (CTX-02; −12.5 to +22.5; −6.7 with a
  stronger model). Neither reached the gain set before the run, so harness gets a field for neither. On the 17
  questions without a precedent the list gained 7.4 (+1.5 to +14.7); that is a hint, not a finding.
- **Agents are told to ask before they change real data in use, backup or not.** <!-- cli fix data-in-use-asks -->
  The playbook `authorization` let an agent go on once a restore had been tried. While somebody is using the data it now
  says to ask first (`data-loss`): they meet the damage before the restore does. Data nobody uses stays as it was. What
  harness stops by itself has not changed: it [does not see](docs/authorization.md#what-it-does-not-catch) what a script
  changes, and does not recognise every statement typed at a database.
- **A task that does not say why is named before the work starts.** <!-- cli feature missing-reason-named -->
  Of 34 tasks opened in [one repository](https://github.com/Danceiny/gotry/pull/735) in eight days, 16 said why.
  `harness brief` now shows the reason of the task in hand: its goal, else what makes it important or urgent, else the
  reason of the task it is part of. Where there is nothing beyond the title, it says so, and asks for the owner's words
  rather than an invented reason. The work order of `harness delegate` carries the same reason; without one it tells
  the seat to take the way that is easier to undo. It also asks for a line `CHOSE` in the reply: what the order left
  open and the seat decided. The contract and the skill show `--goal "<why>"` where a task is opened, and a goal counts
  as the reason for `important`, unless it is the title once more.
- **A mistake that comes back is not at once a missing check.** <!-- cli fix repeated-mistake-asks-first -->
  The first question is whether the rule was in front of whoever made it. `harness lesson add --same`, the session
  brief and `harness retro` used to ask for a check at once. If the rule was out of sight, they now say to write it
  where the work starts. A check is for words that did not hold.
- **The hints after `harness task new` name the task when it is not the one in hand.** <!-- cli fix hints-name-the-task -->
  So does `harness dod list -t`. `harness task edit --why-important`, `harness dod add` and `harness task due` were
  printed without an id: typed for a task that was only queued, they put its reason, its acceptance and its date on
  another one.
- **A removed member is refused whichever way it learns, and the test no longer demands one of them.**
  `tests/team.rs::a_named_service_is_reached_by_named_members_only` ended by asking a removed machine
  to open the forward again and requiring exit 0 from it. Both outcomes are the property the test is
  named for: the hub refuses the machine, and once the removal reaches the machine's own copy of the
  roster `team use` refuses before opening a port at all, with `team: this machine is no longer on the
  roster`. Which one happens is a race the test does not own, so it was green in CI and red, 3 of 3,
  on a container where the removal lands first. The last step now accepts either and still fails if a
  removed member reads the service. `unit tests: 2053 of 2053; parts: 115, 0 failed`.
  - *This is not claiming* that the product changed: nothing in `rust/src` is touched, and the refusal
    in `team::live_roster` is the behaviour the test is named for. Nor is it established why CI turned
    red at `921d56b9` when the same test passed at `3d53135d` with the same test code; on the machine
    here it fails at both, so the timing that decides it is not the merge.
- **The team network plan records a run on three real machines (Refs [#549](https://github.com/Danceiny/harness/issues/549)).**
  [docs/team-network-plan.md](docs/team-network-plan.md#phases) says what crossed between machines on separate networks
  and which checks have still not been run.
- **Two sessions fixed the same two defects, hours apart, each after a full gate.** A bare `TempDir`
  in `tools.rs` was found and fixed twice (#591, #597), and git's two spellings of UTC in
  `evolve/queue.rs` twice (#598, #601); one of each pair was thrown away. `CONTRIBUTING.md` now asks
  a session to name the file or test it is starting on, without waiting for an answer, and to leave
  alone what another session has named.
- **A gate run in a checkout its session keeps using is testing whatever that session did next.**
  `make verify` was started on `main` in the working copy the session went on switching branches and
  merging in, and came back red on
  `changelog::nothing_was_added_to_the_newest_release_after_it_was_dated`; the same tree passed that
  check on a re-run. The check reads git history (`git show <dated>:<file>`), so it was never a
  function of the tree alone. `CONTRIBUTING.md` now says to run the gate in a worktree of its own.
  The red was not main's, and no finding was drawn from that run.
- **`harness gc` says how much memory and processor it gave back, next to the disk.** <!-- cli feature gc-memory-and-cores -->
  Two leftover programs held 2.8 GB and 7.2 of 14 cores, and the answer named only the disk. A registered process and
  everything below it is now measured just before it is stopped, and the answer adds up what is really gone: `Reclaimed
  1.1 GB of disk, 2.8 GB of memory and 7.2 cores.` Only what was measured is named, and `at least` says that there was
  more. Memory that several processes share counts once, on macOS and on Linux
  ([how it is counted](docs/concepts.md#leases-and-reclamation)). `harness gc --dry-run` says the same for what would go,
  and names what would be kept, with the reason. The disk in the sum is what went: session records and what a cleanup
  command took away are in it, what could not be removed is not.
- **The notice about a shortage covers memory too.** <!-- cli feature memory-shortage-notice -->
  At 90% in use (`[resources] memory_percent`, 0 turns it off) the next prompt says so once and names the task whose
  registered processes hold the most. The cores it names are now measured over half a second on macOS too, where `ps`
  gave an average over up to a minute.
- **A small team's machines work together over one network (Refs [#549](https://github.com/Danceiny/harness/issues/549)).** <!-- cli feature team-network -->
  `harness team server` and `harness team join` set up an EasyTier overlay network with a signed roster. Members send
  asks, progress summaries, announcements, messages and task transfers to each other, directly where they can and
  through a sealed offline mailbox otherwise. Shared follow-up facts and named services go over the same network.
  See [docs/team-network.md](docs/team-network.md).
- **A different test still reddens that set, and it is not this one.** After the home fix above, the
  three-second combination that reproduced the timeline failure went red 2 of 6 rounds on
  `task_recall::tests::a_bridge_answering_with_more_than_a_pipeful_is_not_killed_for_it`, a test the
  home survey does not cover because nothing about it writes a journal. Two whole-library runs in one
  process, 2024 of 2024 each, did not show it. *This is not claiming* a cause, a frequency or that it
  is concurrency at all: it is written down so the next single-process run is not read as proof that
  one process is now deterministic.
- **Accept and close a task from the desktop checklist (Refs #552).** <!-- desktop feature accept-and-close -->
  Confirm or waive items, run the checks, update the handoff and close the task once every check holds.
- **Desktop checks GitHub before closing linked tasks.** A merged pull request and completed issue can now be reconciled with local acceptance. <!-- desktop fix sync-closed-tasks -->

- **git spells UTC two ways, and the upstream walk now reads the instant instead of the spelling.**
  `evolve::queue` asks git for `%cI` and kept the string. git 2.43 writes `2026-12-20T04:00:00+00:00`
  where newer git writes `…Z`, so
  `evolve::queue::tests::the_upstream_walk_reports_a_merge_that_resolved_a_pin` failed on one machine
  and passed in CI -- red 2 of 2 here on the commit before it was noticed, green there. Worse than the
  spelling: these strings are compared with `>` to find the newest commit, and an offset sorts by its
  digits rather than by its instant, so `04:00+08:00` reads as newer than `04:00+00:00` while being an
  hour older. The timestamp is now parsed with `util::parse_iso` and written back with `util::iso`,
  the one way this project writes an instant, which settles both.

- **A git that does not answer no longer turns your checkout into another one.** On an overloaded machine `git` can run out of its
  time limit. harness then took the directory for one outside any repository, said nothing and exited with 0: `harness lease add`
  booked a lease without its task, `harness done` accepted a loosened `.harness/project.toml`, and a request for approval was filed
  a second time. The checkout is now read from git's own files, and the hook before `ls` starts no `git` at all. Where neither the
  files nor `git` can tell, a command ends with exit code 1 and `cannot tell which checkout … Nothing was done.`
- **`make verify` gets through on a Mac whose security software looks at every file.**
  On a 14-core company Mac, at a load of 35 to 77 from other work, the gate did not get to its end: after thirty minutes
  79 of 133 parts were green and six were red. The cores stood idle meanwhile. Whatever makes, opens, renames or deletes
  a file there, or starts a program, waits for the scanner, and fourteen processes of fourteen tests each queued up to
  196 programs for it. Measured there: 14 programs at a time get 2.4 a second started, 42 get 6.0, 168 get 7.1, and each
  of those waits 22 s instead of 6. So on a Mac with such software `scripts/rust-test.sh` runs two processes for each
  core and two tests at once in each. Everywhere else it runs as it did. The tests also make fewer files: scratch
  repositories go without sample hooks and upkeep, and `host_102`, `host_104`, `host_105`, `org_x1` and `org_x2` run
  their suite once instead of once for each test. At a load of 32 to 78 all 164 parts now run in 23 minutes; the one
  that was red was the formatter, over four files of this change, formatted since. *This is not a claim* that it always
  fits into thirty minutes there: in an hour in which one operation on a small file took 66 ms at the median, it took
  42.
- **A time limit in a test ends what hangs, and says nothing about the product any more.** <!-- cli feature patience -->
  `eco_02` gave a rehearsal 300 s that takes 137 s on its own, `judge` waited for a fact that harness leaves out when
  git needs more than half a second, and `lanes` gave 180 s to lanes that were still going forward: on a busy machine
  they were red with nothing wrong. Harness has such limits of its own for git, for a lock that another harness process
  holds and for most other programs it starts, and goes on without the answer. `HARNESS_PATIENCE=<seconds>` is the least
  that it waits for each of them. The gate sets it to ten minutes, and so does a clock that `HARNESS_NOW` pins, on which
  no time passes.
  The limits in the tests themselves now end only what hangs, and a test about a limit keeps it and says so. The tests
  that changed were run with a git, or another program they wait for, made slow on purpose: red before, green now.
- **No test reads the git configuration of whoever runs it, and the gate names the one that does.**
  Where `core.hooksPath` pointed to a program that scans each commit, one commit in a scratch repository took 5.9 s
  instead of 1.6 s; `submodule.recurse` turned a suite red that is green elsewhere. 33 of 97 test files kept their git
  from it. Now all do, and `make verify` gives each part a configuration that has git write down who reads it: that
  part is red, with the command and what started it. *This is not a claim* about a test that clears the environment and
  brings a home directory of its own: the gate does not see its git, which finds only the system-wide file there.
- **A push that git is too slow to explain no longer goes through in silence.** <!-- cli fix slow-git-push -->
  The guard asks git which branch a bare `git push --force` goes to, and gives it three seconds. A git that took longer
  read as a push of no branch, so on main the push went through without a word. No answer in time is now an answer of
  its own: the branch is taken for a protected one, and of a push to another remote the guard says that it cannot tell
  whose repository it goes to.
- **`harness rsi reverify` has git write the two trees it compares.** <!-- cli fix reverify-trees -->
  It unpacked a `git archive` with `tar` and then touched every file. The Mac above took 17 minutes over the 3005 files
  of this repository that way; git itself, through an index of its own beside the directory, takes one second.
- **A command opens fewer files.** <!-- cli fix fewer-file-opens -->
  `/dev/null` was opened for each stream of each program harness starts, and `/dev/urandom` for each id. Nine everyday
  commands now make 443 file operations together instead of 560.
- **An org pack has two minutes to arrive, as a mirror and the exchange have.** <!-- cli fix org-pack-time -->
  It had thirty seconds, and a slow machine was told that the pack could not be fetched.

## [0.2.17] - 2026-12-29
- **A test that drives a journaling path now owns its home, so it cannot redden a stranger.**
  `tools::tests::a_declaration_that_the_machine_lacks…` made a bare `TempDir`, which leaves
  `HARNESS_HOME` pointing wherever it already pointed. Under `cargo test` that is whichever concurrent
  test holds a `Home`, so its `tool.declare` record landed in the timeline test's machine, dated by the
  real clock because `HARNESS_NOW` was not its own either. One record a year before that test's window
  suppressed the leading `no data` row, and
  `timeline::tests::records_with_different_zones_stand_in_one_order_with_their_sources` went red for a
  defect it had no part in. The gate never saw it: `scripts/rust-test.sh` shards into 113 processes, and
  the collision needs one. Caught by naming the writing thread from inside `journal::log`. Probed both
  ways on a 3-second combination: red 3 of 3 before, green 5 of 5 after. A survey of the whole library
  with the same instrument found 1045 homes written and **none written by two test threads**, so this
  was the only one. `testutil::Home` now says at the point of choosing it why a `TempDir` will not do.
- **The testing playbook names the empty result read as proof of absence.** Four times in one night a
  probe that could not have matched was read as nothing to find: `grep -c '^not ok'` against a CI log
  whose every line carries a timestamp (0 hits, while the failure sat at line 409, which produced a
  wrong diagnosis that was nearly acted on); an exit code taken from the end of a pipe, twice; and a
  suite of green tests run against a tree where the merge had silently failed. The page was at 5999 of
  its 6000-character budget, so the line was paid for: the evidence sentence in the opening section no
  longer repeats what steps 5 and 7 spell out, and step 6 no longer repeats the mocking anti-pattern
  listed below it. Both cuts restate nothing the page loses. 5999 → 5976.
- **The guidance says that `actor` and `merged_by` name a credential, not a person.** A session that
  calls the GitHub API with the repository owner's credentials is recorded as the owner, so those
  fields cannot tell a human who clicked from an agent that called, and the webhook marks `actor`
  untrusted for that reason. Two sessions read one as a human's act on 2026-12-28, hours apart: the
  second saw `merged_by` on a pull request the first had merged by API one second earlier. The first
  correction stayed in one session's notes, which is why the second session could repeat it -- so it
  is written where the repository carries it.
- **The H3 page says where the product makes a worktree and when it leases it, and a test keeps the list honest (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `harness gc` now names the worktrees of its checkout that no lease covers, which raised the question the page could
  not answer: of the worktrees harness itself makes, which are registered? Counted from `rust/src` outside test
  modules, there are six places, and every scratch tree among them is leased — but two of them, `replay_one` in
  `evolve/mod.rs` and `lane start` in `lanes.rs`, take the lease *after* `git worktree add` returns, where
  `correct.rs`, `rsi_seeds.rs` and `rsi rollback` take it first and give it back if the add fails. The page lists all
  six with what each makes and when its lease is taken, and `docs.rs` holds the list to the code:
  `the_h3_page_names_every_place_the_product_makes_a_worktree` counts the sites and fails if the count changes or if
  either language's page stops naming a file that makes one. Checked both ways: with `evolve/mod.rs` taken out of the
  English page the test says `does not name evolve/mod.rs, which makes a worktree`, and with a seventh site added to
  `rust/src` it says the places changed and prints them; it passes again with both undone.
  **This is not a claim that anything was left behind.** The window at the two late-lease sites is between two calls
  in one process; no test outside that process can see it, so it is an ordering argument and the page says so. Nothing
  is known to have been left behind that way, and no code moved in this change. **It also corrects an earlier count of
  mine**: a survey in this session said five sites and named three, having matched the message strings around the
  call rather than its argument list, and so missed `correct.rs`, `rsi_seeds.rs` and `evolve/mod.rs` — two of which
  are the ones that lease first. `make verify` is `unit tests: 2012 of 2012; parts: 113, 0 failed` on Linux. The two new tests are in
  `rust/tests/docs.rs`, which the gate counts in `parts`, not in `unit tests`, so that line does not move.

- **A failing `rec-08` replay now says why.** `replay.sh` prints the test summary through a filter that
  keeps four line prefixes, and a failing case's traceback is in the lines right after its `not ok -`,
  so the filter dropped it; the failure path's `tail -40` could not stand in, because a failure early in
  the run is further from the end than any fixed number of lines. Measured on 2026-12-28 in CI: `not ok`
  at line 409, the summary at 453, `tail -40` four lines short — `rec_08` went red on macOS with the
  reason nowhere in the log (`Traceback` 0 times, `AssertionError` 0 times in the whole job). Reproduced
  here on Linux by failing one case early, so this was never platform-specific. The failure path now
  prints the whole file. Probed both ways: before, the reason appears 0 times; after, twice.

- **CI's macOS answer on main can lag by hours, and that is now written down (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  The macOS job keeps one run at a time on main and lets only the newest commit wait, which was measured against
  the alternative. The cost was not written anywhere. A commit displaced from the waiting place is cancelled,
  so with merges about six minutes apart against a job that needs 32 to 60, a run of commits on main can hold
  no completed macOS answer at all — on the one platform where the day's only real product defect could be
  seen. Measured on 2026-12-28: of the last 100 completed CI runs on main, 46 were `cancelled`, 29 failed and
  25 passed. The owner accepts the lag; what
  changes is that `CONTRIBUTING.md` and the workflow now say a `cancelled` macOS check is neither a pass nor a
  red, and that a pull request's own completed checks are to be read before it is merged. This claims nothing
  about coverage: nothing runs more often, and a macOS-only defect can still reach main unseen. The same
  displacement also makes the whole run read `cancelled` when every Linux job passed — four commits of main
  read that way on the day — so the guidance adds: on main, read the jobs, not the run. And which side gets
  an answer is not symmetric: a pull request's concurrency group is its own ref, so each has a waiting place,
  while every commit of main shares one, so a pull request's answer arrives sooner and is the one to read
  before merging.
  **A sentence in this entry was wrong and the way it was wrong is the part worth keeping.** It said the last
  ten commits of main *finished none* on macOS. Re-measured the same evening, seven of the last fifteen had a
  completed green macOS check, four were `cancelled`, one failed, one had no run and two were still going.
  The first reading was taken while several of those runs were still in flight: a count of what has finished
  at this moment is not a count of what finishes. `CONTRIBUTING.md` now carries that distinction beside the
  number, because the number will go stale and the distinction will not.

  A pull request's head branch is not pushed to "update" it, either: that makes a new commit, GitHub starts
  a new run and cancels the one being waited for, so the answer lands on a head nobody is merging. Merging
  needs nothing pushed — it reads the pull request's own head — so push only when GitHub reports a conflict
  it cannot resolve. Learnt the second time, after a macOS check read as complete and green, `main` merged
  into the branch, and the merge taken at `mergeable_state: unstable`, which is GitHub saying a check has
  not finished.

- **The text loaded into every session no longer teaches the reader to send an evidence id in place of what the run printed (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `rust/data/skill/SKILL.md` said of `harness prove`: *“prints an evidence id: cite it instead of pasting logs.”*
  An id names a record that lives on the machine that made it. Cited to someone who cannot read that machine — in
  a pull request, an issue, a handoff — it is a serial number; on a machine given back when the session ends the
  record is soon nowhere at all. Several sessions did exactly that today, in pull request bodies, and no reader can
  resolve one of those ids. The line now reads *“cite it with the result line, not instead of it”*, which keeps what
  it was for (do not paste whole logs) and drops what was wrong. A check holds it: the always-loaded text may not
  say `instead of pasting`, `instead of the log` or `rather than pasting`. This is a rewording inside a budget with
  48 characters to spare, not a new rule, and it makes no record reachable that was not reachable before.

- **A merge that drops a changelog entry is a finding, not a quiet success (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  Every changelog check this repository had asks “is something here that should not be?” — the same entry
  twice, an entry inside a dated section, the two languages disagreeing. None asked “is something gone that
  should be?”. A merge resolved by taking one side whole — which is what a script that resolves the two
  changelog conflicts does — drops the other side's entries and leaves a file that passes all three: nothing
  is listed twice, nothing sits in a dated section, and because both languages lose the same line the two
  files still agree. The change then ships with nothing in the changelog, which CONTRIBUTING.md requires.
  `nothing_a_merge_joined_is_lost_from_the_changelog` (`rust/tests/changelog.rs`) asks the other question of
  the merge the working tree stands on: `HEAD` and `MERGE_HEAD` while a merge is being resolved, `HEAD`'s
  parents once it is committed — the tips #570 taught this file to find, not a second way of finding them.
  An entry is known by the **bold title** its line opens with, and is reported when it stood under
  `[Unreleased]` on a side, is nowhere in the merged file, and was not in the file at the merge base either.
  The first condition allows a release, which moves an entry into a dated section rather than losing it. The
  last is what makes the check usable: an entry both sides already had and the merge no longer has was taken
  out by an edit somebody wrote, because no resolution of a conflict removes a line neither side touched.
  Measured on Linux on 2026-12-28. Over the 500 most recent merges on `main`, the rule without the
  merge-base condition reports 25 commits in `CHANGELOG.md` and 25 in `CHANGELOG.zh-CN.md`; with it, 2 and 3.
  The 23 it drops are one thing — an entry reworded on one side, whose old title every later merge of `main`
  saw go missing again. Of the 2 that remain in English, one is a **real drop that shipped**: `ee706e2d`
  lost “Preview old Cargo test executables separately.” from both files, and `--cold-tests` is on the
  binary's command line today with no changelog line anywhere. It is not restored here; that is a change to
  the changelog, not this change.
  The negative probe, run against this repository's own history: pointed at `ee706e2d` the check reports that
  entry in both languages, naming the two parents, and is silent in both once the one bullet is put back. A
  real `git clone --depth 1` is refused rather than answered: its boundary commit is grafted to no parents,
  so a merge there reads as an ordinary commit and the check would pass having compared nothing.
  **What this does not establish.** It cannot tell a deliberate removal from an accidental one in the case
  that matters most — an entry the *other* side added in this very merge, taken out on purpose while
  resolving, reads exactly like one the resolution lost; the escape is to commit the merge with the line and
  remove it in a commit of its own on top. A reword during the resolution reads as a drop for the same
  reason, at a measured one merge in 500 per file. Matching on the bold title says nothing about a body that
  was mangled while the title survived, and a bullet with no bold title is matched on its whole text, where a
  reflow reads as a drop. A commit written on top of a merge takes the merge out of `HEAD` and the check
  stops asking. Nothing here sweeps history: the drop at `ee706e2d` was found by a one-off probe, not by the
  gate. Octopus merges are read but not tested; this repository has none in the 500 scanned.

- **A machine whose clock reads earlier than the records it already holds silently lost later work to earlier
  work (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `peer.rs` used the clock here as the authority on which of two records is newer. Four places did it:
  `apply` cut a peer's stamp down to the local clock (`item.stamp.at.min(now)`) and then compared *that* with
  its own stored stamp, which is not cut down; `refresh` dated a change `now` whenever the record's own time
  was not believable by that clock; and a removal was dated `now` too. On a machine whose clock reads earlier
  than what it has already written — put right after running fast, back from a snapshot, or, in the unit tests,
  pinned by another test's `HARNESS_NOW` — all three produce a time *before* the record being replaced. The
  other side then rejects the newer record, the removal never lands, and the two machines stay apart for good:
  no error, no message, `taken: 0`. Where the two times collapsed to the same value, the winner was decided by
  `rev`, which is a digest of the content, so which edit survived depended on its text.
  The fourth place is the one that falsified the comment the other three were written around. `refresh` took a
  record's own `updated` unclamped the first time it saw it, so a file claiming the year 3000 sat in the index
  at the year 3000 and beat every honest edit after it, for ever. That was already true on `main`, found by
  looking for a counterexample to the fix rather than for more of the same bug.
  Now the time a record says it was written is what decides, the clock here only bounds what is *kept* — on
  first sight as well as from a peer, so a clock far ahead really does not sit in the index as a time nothing
  later can beat — and no stamp is ever written at or before the one it replaces. Four tests cover the four
  places; each fails if its own line is put back.
  What the fix does **not** reach is written down rather than left implicit. `memory` records the second a record
  was written in, not the millisecond, so two changes to one record inside the same second carry the same time and
  the higher `rev` — a digest of the text — wins on both machines. They converge; which of the two they converge on
  is arbitrary. `docs/concepts.md` promised "the later change of a record wins" without that qualification, in both
  languages; it now says what the product actually keeps, and
  `two_changes_inside_one_second_agree_but_not_on_who_was_later` asserts exactly that and no more. `records`/`apply` gained private `records_at`/`apply_at` taking the clock as an argument, so the
  tests can say what this machine's clock reads without setting `HARNESS_NOW`, which is process-wide and would
  pin the clock for every test running beside them.
  **What this does not establish:** the gate was red on CI for `peer::tests::of_two_changes_the_later_one_stays`
  (run 52376947456, job 162007295272, main `fc088526`). That test observing a pinned clock is measured — 148
  sightings in 12 instrumented runs of its shard — and a clock an hour behind during `apply` reproduces that
  run's output exactly, by hand. The two were never caught together in one unforced run: 155 runs of the test as
  it stands (20 with its shard alone, 20 with four copies of the shard at once, 100 beside tests that pin the
  clock, 15 under the full eight-shard gate load) produced no failure. So the CI failure is explained by
  measurement at every step but the last one. `HARNESS_NOW` is pinned from 98 call sites in 26 files, so this is
  a hazard for any test that reads the real clock, not for `peer` alone; that is not fixed here.
- **The changelog line for `--cold-tests`, lost by a merge, is back (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `resource reclaim --cold-tests` is on the binary's command line (`rust/command-line.txt:215`) and shipped in
  0.2.16, which was dated at 20:01 UTC on 2026-12-28, long after the work landed. Its entry never got there:
  the merge `ee706e2d`, at 04:51 UTC the same day, resolved both changelogs by taking the side that did not
  have it, and no check noticed — the ones that exist ask whether an entry is duplicated or has leaked into a
  dated section, never whether one went missing. The original words are restored here verbatim from the
  merge's own parent `20438556`:
  *“Preview old Cargo test executables separately. The opt-in `--cold-tests` mode checks Cargo fingerprints,
  merged linked worktrees, process activity and build locks before reclaiming debug test programs.”*
  It stands under `[Unreleased]` rather than in 0.2.16's section, where the release that shipped it would put
  it, because a dated section is fixed once it is dated. So what is new in the next release is the record, not
  the feature. This claims no fix to the merge that dropped it and adds no check that would catch the next one.

- **The refusal that sets aside a run from before the task says why, and the rule has a test (Refs [#435](https://github.com/Danceiny/harness/issues/435)).**
  `claims::attestation` sets a cited run aside when `meta.started` is earlier than `task.created`, with the reason
  `ran before this task existed`. That reason was written nowhere a reader could find it: not in `docs/`, not in
  `rust/data/`, and not in the `attestation` doc comment, which explains the rules on either side of it — an agent's
  word is not evidence, a run that did not pass supports nothing and a refusal after one names the run rather than the
  quote (#435). So the refusal told the reader *what* had been set aside and left them to guess why it was worth the
  re-run it costs. On 2026-12-28 it cost one: a session re-ran `make verify` for 294.8 s on a tree identical to the one
  its first run had used, because that first run had started before it created the task record. Both runs returned
  `unit tests: 2003 of 2003; parts: 113, 0 failed`. The rule itself is unchanged. The refusal now reads
  `ran before this task existed: its result was already in hand when the item was written, so the item could have been
  written to fit it`; the same reason is in the `attestation` doc comment and in the “Signing off” list of
  `docs/fundamentals.md`, beside the failed-run rule it sits next to in the code. And the rule now has a test,
  `claims::tests::a_run_that_started_before_the_task_existed_is_set_aside_and_says_why`: it records a green run that
  is not a command which passes whatever the work is, creates a second task a second later, and holds that citing the
  earlier run against the later task is refused with the reason — bare, and with the words quoted from the run's own
  output, where the run and not the quote must be what is named. Both legs that have to stay standing are held too:
  the same command run after the record is taken, and the earlier run still attests the task it was run under.
  **This is not a claim that the rule is the right one.** The PR that carried this change puts the question to the
  owner and does not answer it in code. What was established: a run records `head` and `dirty`, so “on the same
  tree” is expressible — `upkeep::comparable` already spells it `dirty == Some(false) && !head.is_empty()` — but
  only for a run on a clean committed tree, which a tree mid-task usually is not; and a Definition-of-Done item
  carries no moment of its own (`at` stays empty until the item is attested, and `dod add` writes no history entry),
  so `task.created` is the only anchor the record offers today. What was not established: how often the rule fires in
  real use, how often it fires on a run that would have been sound, and what a same-tree rule would admit that the
  time rule refuses. Measured on Linux, 2026-12-28: `make verify` is `unit tests: 2005 of 2005; parts: 113, 0 failed`,
  one unit test more than before. On a shallow clone it is not —
  `nothing_was_added_to_the_newest_release_after_it_was_dated` refuses to run there rather than pass without looking,
  which is that check working, not a finding about this change; `git fetch --unshallow` first.

- **The worktree probe asserts the path git names, not its resolved form (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `gc_names_the_worktrees_of_this_checkout_that_no_lease_covers_and_removes_none` checked that `harness gc` prints the
  resolved path of an unleased worktree. `gc` prints the path git recorded, which is the one `git worktree remove` takes.
  It now asks git for the path each worktree goes by and asserts on that: the probe reads the string the product prints,
  instead of a different string that happens to equal it. Checked by running the probe, with this wording, against main
  as it stood before the change (`d77bcd57`): red there, green here — a test change has to stay a probe. The baseline is
  named by commit, not as `origin/main`, which has since moved.
  **An earlier version of this entry claimed the old wording "would have gone red on macOS, where the scratch tree sits
  under a symlinked `/var`". That is wrong, and nothing here rests on it.** Two runs say so. The macOS job of the pull
  request that added the probe passed it — its only failure was `retro::tests::hygiene_asks_for_a_decision_once_a_waiver_has_been_renewed_often`,
  which this does not touch — and the probe carries no `target_os` gate while that job's gate line reads `N of N`, which
  `scripts/rust-test.sh` prints only when every listed test ran. Then the mechanism itself was tried: with the scratch
  tree reached through a symlink, `git worktree add` **records the resolved path**, so git's path and its resolved form
  agree and the old wording passes there too. **There is therefore no known input on which the old wording fails**, and
  this change is a clarity fix, not a repair and not a prevention. It stays because a probe should assert what the
  product prints; the claim that it was saving a red should not have been made without running it.

- **The H2 page says what an evidence id is worth to somebody who cannot read the record.**
  Several cloud sessions did their work in a scratch `HARNESS_HOME` under `/tmp`, ran `harness prove`, and cited the
  ids it printed — `E-20261228-3aeae0`, `E-20261228-8871e7` and a dozen more — in pull request bodies and issue
  comments on GitHub, as the support for their claims. Those homes go when the container is given back, so a reader
  of those pull requests cannot resolve one of them: what is left is a serial number attached to a claim, which is
  close to the opposite of what evidence is for. Carrying a record off the machine was already built
  (`harness evidence mirror`, `[mirror] target` in `engineer.toml`, off by default and set by the human) and this
  page already documented it. What nothing said anywhere was the rule for the writer. H2's failure modes now carry
  it, in both languages: an id written into a pull request, an issue or a handoff another machine opens is only as
  good as the record's reach, and the line from the run — the command, the counts, the exit code — goes in instead
  of the id, or beside it. `both_editions_of_h2_say_an_evidence_id_cited_elsewhere_is_worth_the_records_reach`
  (`rust/tests/docs.rs`) holds both pages to it; with the bullet taken out of either page the test names that page
  and fails.
  **No warning was added to the product, and this is not a claim that none can be.** The candidate — warn when a
  record is written in a home that will not outlive the session and no `[mirror] target` is set — needs an honest
  signal for "this home is temporary", and none was found. A path test is wrong in both directions, measured on
  2026-12-28 in a Linux container: a record written at `/home/user/exp-nontmp/home` is as unreachable as one under
  `/tmp` and no `/tmp` test would fire on it, while `std::env::temp_dir()` (`rust/src/util.rs:696`) is where all 458
  `Home::new(` scratch homes of this repository's own suite live, so such a test would fire on the whole gate. The
  filesystem says nothing either: `stat -f -c %T /tmp /home/user /root` printed `ext2/ext3` for all three. Where
  harness already tests for a temp directory (`rust/src/leases.rs:533`) being wrong means declining to delete; a
  warning inverts that, and being wrong means crying wolf in somebody's real setup. The one fact harness does own —
  the record is on this machine and nowhere else — is already wired into the one place it composes text for an
  outside reader: `harness report lint --pr` answers a bare `E-…` on the `Evidence:` line with "include the result
  and source in the PR alongside any local references" and exits 2. Nothing here measured how often that lint is
  run, or whether a warning elsewhere would have changed what those sessions wrote.

- **The session brief chooses which memories to show by the task in hand (Refs [#14](https://github.com/Danceiny/harness/issues/14), [#260](https://github.com/Danceiny/harness/issues/260)).**
  The brief has four slots for memories and ordered them by type — feedback first, then project, then date — with the
  task playing no part. M12's own case table had written down what that costs: five feedback notes and one pointer
  that names the task, and the pointer is never shown. A memory nothing brings back when it matters is a file, not a
  memory. `memory::for_brief` now takes what the task in hand is about — its title and its goal — and a memory whose
  words the task names sorts ahead of the ones it does not, by how many of those words it carries; the rest keep the
  old order. Words of three letters or fewer, and words almost every task uses (`make`, `work`, `should`, …), count
  for nothing. With no task in hand the order is byte-for-byte what it was, which is what
  `for_brief_keeps_its_old_order_when_there_is_no_task` holds.
  **This is not a claim that the brief now shows the memory an engineer needed.** What the tests show is narrower: a
  memory whose words the task names is shown. M12's two measures — how often the needed memory is in the brief, and
  what share of shown lines a reviewer calls useless — still have no number, before or after. The list of words that
  count for nothing is a judgement, not a measurement, and matching is containment, as `harness memory search`
  counts it, so `page` matches `pagination`. Nor does this touch the row's other half: the OpenViking recall written
  for the brief is still a function nothing calls, and connecting it would not take M12 off **partial** either,
  because by the brief's own reading a capability that waits on configuration or on the agent choosing it is partial
  — and whether a fact is written down at all remains the agent's choice.

- **The release-section check reads both sides of a merge that is not committed yet (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `nothing_was_added_to_the_newest_release_after_it_was_dated` (`rust/tests/changelog.rs`) finds the commit that
  dated the newest changelog section and compares that section with what the release wrote. It searched `HEAD`
  alone. CONTRIBUTING.md tells a contributor whose branch is open across a release to merge `main`, resolve both
  changelogs by hand and run the gate — and in that state the release commit is reachable from `MERGE_HEAD`, not
  from `HEAD`, so the search found nothing and the check reported that "the section was never committed, or the
  file was renamed", neither of which was true. Worse, that red was the same red a correct resolution and a wrong
  one both got: the one state in which the entry it hunts is still cheap to move was the one state in which the
  check could not tell them apart. It now searches the commits the working tree is built on, `MERGE_HEAD`
  included, and when it still cannot answer it names the tips it read instead of guessing why. It does not search
  `--all`: a changelog read out of a branch this tree does not reach says what that line of work released, not
  this one.
  **This is not a claim that this red was ever mistaken for a real finding on `main`**, that any release notes
  were wrong because of it, or that the gate has no other state it mis-answers in. What was measured, on Linux on
  2026-12-28: the gate was run with this repository stopped in exactly that state — `main` merged into a branch
  that predated v0.2.16, both changelogs resolved as CONTRIBUTING.md says, nothing committed — and 1 of 113 parts
  went red, this one; `git log -S'## [0.2.16] - 2026-12-28' HEAD` finds nothing where `HEAD MERGE_HEAD` finds the
  release commit. Two new scratch-repository tests stop a repository in that state and run the check itself: with
  `HEAD` alone both fail, the second of them because the check answers "cannot read history" where the entry is
  in fact inside the dated section.

- **M1: the prompt names the human's stated order only when that order is what holds a task back (Refs [#185](https://github.com/Danceiny/harness/issues/185), [#14](https://github.com/Danceiny/harness/issues/14)).**
  `order::moved` said "the human's order of <when> keeps it at N of M" whenever a task named in that order became
  more pressing and had not passed anything — whether or not the order was the reason. With an outage ahead of it,
  a task the order holds in exactly the place its own key gives it was told the human was holding it: a line that
  invites the agent to ask the human to take back an order that is changing nothing. The board is now compared with
  the board the sort alone would give, and the line is kept for a task that really does stand lower because of what
  was said. The tasks are read once and sorted twice, so the hook does no extra file read.
  Three of the six cases on the M1 page had never been run, and two of them stated an outcome the product does not
  give: a stated order was written there as putting the named tasks ahead of everything, where the code,
  `docs/concepts.md` and `order.rs` all put them in the places they already hold; and a quadrant crossing was
  written as always announced, where `moved` reports what moved, so a task already at the top stays silent. Those
  two cases were corrected to the code and the disagreement is written down as an open question for the owner.
  Every case on that page is now a test of `order.rs`.
  **This is not a claim that M1 is nearer to built.** Nothing yet makes an agent state a reason or a harm; the row
  stays partial for the reason the brief's legend gives. It is not a claim that the "needless announcements"
  measure is 0: one false line was removed, from one cause, and no line count was taken from a real session. The
  held-back line still fires only on a quadrant that improves and not on a severity class that rises, and that gap
  is untested either way; `hooks.rs` still keeps three move lines and drops the rest after the board has been
  recorded as seen, so a fourth move is never reported. The cases were run as tests against scratch homes, not
  replayed through the built binary.

- **`harness retro --hygiene` matched a project by the spelling of its path, so macOS lost its own findings (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  Two places in `retro.rs` picked out a project's tasks with `task.root != project.root.to_string_lossy()`. On macOS a
  directory under `/var/folders` is reached as `/private/var/folders` as well, so a project failed to match itself and
  its tasks were skipped: no renewed-waiver finding, no attention-overload finding, for the project you asked about.
  The gate's macOS job caught it where every Linux run of `make verify` stayed green. Both now compare project ids, the
  way `debt.rs` already did, and the test reaches the same project through a symlink — it fails without the fix.

- **Stop sends the agent back to finish its own to-do list (Refs [#494](https://github.com/Danceiny/harness/issues/494)).**
  A final reply that ends on a "TODO", "Remaining" or "待办" list is refused until that work is done, with or
  without a claim of success. Each item left behind cites a blocked task or a pending request on its own line.
  Dropping the list without a new result does not end the check.

- **`harness gc` reads the one book outside its own: the checkout's git worktrees (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  [#558](https://github.com/Danceiny/harness/pull/558) made `gc` name the three books it reclaims from — leases, expired
  evidence, stale session records — because "Nothing to reclaim." had been read as a statement about the machine. The
  wording was fixed; the blindness was not. On the day that landed, one session left two prunable worktrees behind and
  another left fifteen, six gigabytes, and `gc` printed that same sentence at both. `CLAUDE.md` asks an agent to register
  what it starts with `harness lease add`, and nobody registers a worktree, so `gc` could never learn of one.
  `gc` now runs `git worktree list --porcelain` on the checkout it stands in and names every worktree no lease covers:
  what it holds, and, when its directory is gone, that `git worktree prune` clears the record. It names them and stops
  there. A worktree `gc` did not register carries no proof that it is not another session's checkout or the one somebody
  is working in, and the brief's "register only on proof" is the reason harness kills nothing on a guess; the line it
  prints says so, and offers `harness lease add worktree <path>` or `git worktree remove <path>` as the engineer's call,
  not harness's.
  **This is not a claim that the machine is clean once `gc` is quiet.** `gc` still cannot see a process, a container, a
  scratch tree or anything else nobody leased, and it says that in as many words. It is not a claim that worktrees are
  reclaimed: nothing is removed that was not removed before, and no measurement here says how much disk that would free.
  The survey is in `harness gc`; the background `harness gc --auto` a hook starts is unchanged, so a hook stays quiet.
  How it is known: two probes that fail on the product as it was and pass on the product as it is — a unit test
  (`gc_names_the_worktrees_of_this_checkout_that_no_lease_covers_and_removes_none`, which also asserts the worktree is
  still there afterwards and that a leased one is not named) and a golden case replayed through the real binary
  (`leases/gc-names-a-worktree-no-lease-covers`). The first draft of the survey was **silent** in that golden world,
  because it asked for an adopted project and the corpus has none; it reads the checkout from git when there is no
  project, and the golden case is what found that. Cost measured on this machine: a worktree of 20,001 files adds
  about 37 ms to a `gc` run. A `node_modules/`-scale tree of hundreds of thousands of files was **not** measured.

- **The RSI-012 pilots copy the build directory under the lock cargo itself takes (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `experiments/rsi-012/pilot.py` and `round2/round2.py` each copied the repository's whole `target/` into a scratch tree
  and ran `harness rsi reverify` against the copy. That directory is shared: `scripts/rust-test.sh` runs the gate's parts
  four at a time, one of them (`rest`) runs `cargo test --workspace`, which writes here, and the script's own comment
  records that a `cargo test -p harness` removes `target/debug/harness` and puts it back. A copy taken while cargo writes
  is neither tree, and says nothing about it: what comes out, two minutes later, is a verifier verdict that reads as a
  finding about the candidate. Cargo guards the directory with `debug/.cargo-lock`; a plain `shutil.copytree` ignores that
  lock, which a probe shows directly — with the lock held, the old call copies and the new one refuses. The copy now takes
  the lock, waits up to ten minutes, says out loud when it waited, and refuses with the condition named rather than copying
  a tree that is being written.
  **This is not a claim that it explains any particular red.** A `the_rsi012_tests_hold` and `the_rsi012_round2_tests_hold`
  that failed on a verifier verdict of `reject`, then passed on the next run of the same tree, is what sent us looking;
  nobody has reproduced a torn copy producing that verdict, and this change does not show that it did.
  What is measured and written on the RSI-012 page: cargo 1.100.1 holds `debug/.cargo-lock`, `.cargo-build-lock` and
  `.cargo-artifact-lock` for 99% of a 32.6 s rebuild, so the lock this takes does serialise the copy; truncating the
  largest `debug/**/*.rlib` in the copy right after it is taken does not flip the verdict; and the copy is worth keeping,
  because the same single test takes 91 s with it and 136 s without. **Six runs that bear on the question all ended
  in `accept`** — three with the copy taken, lockless, while a `cargo build -p harness` held the lock and was recorded
  as still running when the copy finished, and three with the copy damaged on purpose (largest `debug/**/*.rlib`
  truncated by half; `debug/build` removed; `debug/incremental` removed). Three further runs started a build alongside
  without forcing the overlap and recorded nothing about it, so they are not counted. Six runs in which a torn copy
  did not turn the verdict is not a proof that none can; what they do show is that cargo rebuilds what it cannot use. Part of the reason is in the same runs: the copy takes 0.7–0.9 s, a
  window under a second in a 90 s part. The lock stays anyway — it costs nothing when
  nothing else is building. What stays untried is on the RSI-012 page.

- **One target directory, whichever directory cargo is run from (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  The crate lives in `rust/` and `rust/.cargo/config.toml` sends its artefacts to `<root>/target`, where the `Makefile`,
  `scripts/rust-test.sh`, the shell tests and every experiment run `target/debug/harness`. But cargo reads
  `.cargo/config.toml` from the current directory upwards, not from the manifest, so a `cargo build --manifest-path
  rust/Cargo.toml` started at the repository root went to `rust/target/` instead — a second tree, gitignored, that nothing
  in this repository reads. You built, the scripts ran an older binary, and nothing went red. That is what it cost: an
  engineer who had just changed the message `gc` prints ran the binary, saw the old message, and went looking for a second
  code path in the source before finding the second tree. A `.cargo/config.toml` at the root now names the same
  `target`, so the answer no longer depends on where you stood, and `rust/tests/build_layout.rs` asks cargo from the root,
  from `rust/` and from a third directory and fails if they disagree — it failed on the first of those before this change.
  Stale `rust/target/` trees from earlier builds are left alone: they are nobody's to delete from a test.

- Completing a task no longer prompts for a report. With `advisory_reply_style` enabled, ordinary replies can omit report sections and bold emphasis or introduce the answer with a colon. Explicit reports and evidence checks retain their requirements. The turn journal counts repeated prose. Routine park and completion notifications deduplicate accepted deliveries. [Details](docs/concepts.md).
- **`harness gc` says what it looked at (Refs #14).** It knows about leases, evidence and sessions and
  nothing else, but it said "Nothing to reclaim." -- a sentence about the machine. An engineer read it that
  way and left prunable git worktrees behind believing the opposite. It now names the three things it
  checked and says that anything started without a lease is invisible to it.

- **The gate's load-sensitive tests read what they test, not the wall clock (Refs #499).** A stop of a leased process is read from the naps its poll
  takes (`lease release` hands the sleep to the test); the time two long-line authorization tests take is read as the CPU time of the thread that
  does the work, which a busy machine cannot stretch; and the waits in the lanes tests count their own looks instead of seconds, so a loaded
  machine gets the same number of them. Each went red under load on a product that had not changed. No test is deleted and no bound is raised:
  `rsi compare`'s scripted agent keeps the 120 s budget it has had since #495, measured here under load.

- **A heading over a block of statements is no longer deleted as a restatement, and a false alarm can be answered once (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  `harness comments scan` made 3 findings on this repository's own 1,115 source files and 2 of them were wrong — `# build flags`
  above a call whose only matching words were inside `"--build-flag"`, and `// export refusals` above
  `let approval_refusal = &report["approval_refusal"];` — both headings over a group of assertions, both flagged because the
  rule gave every verb in the comment a free pass and then matched a single remaining word. Two rules with stated boundaries
  fix them: the words of a string literal are data the statement carries and are taken out before the comparison, and a comment
  with no determiner (`the`, `a`, `this`, `its`) must say every part of one of the statement's names, so "refusals" no longer
  counts as naming `approval_refusal`. Findings on this repository go from 3 to 1, and the 1 is a restatement; the labelled
  sample is unchanged at precision 1.000 and recall 0.368, because both rules only take findings away.
  Every comment is now decided by one named rule and the rule is reported, and
  `harness comments score <samples.json> --misses` prints the rule that decided each labelled comment the scanner got wrong —
  which answers the page's open question with a count: all 12 missed restatements are stopped by word overlap as well, even
  when their opening word is counted as a verb the list already knows, so widening the verb list buys no recall.
  A finding recorded by `harness comments keep` (with a reason) or `harness comments replace` (with a proven check) is no
  longer reported again, keyed on a digest of the comment's text so the answer follows the comment when lines move; the count
  of answered findings is still printed and `harness comments scan --all` shows them. A false alarm is annotated once, in the
  ledger, where it costs a reason and a name — rather than worked around with a magic word in the source.
  The brief's three contradictory "every row was read against the code again" lines, left behind by a merge in both editions,
  are resolved to the one that is their union.

- **Release notes list only what changed since the previous release.** The tags the release workflow makes sit beside `main`, so GitHub could not tell which release came before and started the notes at v0.2.6 each time. The workflow now names the highest published version below the new one.

- **The brief says once that its rows were read against the code (Refs #14).** `main` carried that
  attestation three times with three different date lists, one the union of the other two: two branches
  each appended their own date to their own copy and git merged both without a conflict, which no test
  caught. The surviving line is that union, and no two of the brief's prose paragraphs may now open
  alike — compared by their opening, which is what such copies share, and naming no word of the
  sentence, since each edition writes it in its own language.

- **`harness rsi reverify` pays for what it measures, not for rebuilding what it already knows (Refs [#14](https://github.com/Danceiny/harness/issues/14)).**
  Measured first, on a 4-core machine: of the 115 s one reverify took, the golden corpus replay was 71 s, the two cargo builds 39 s,
  and the fold the verdict actually rests on 1.3 s. Two things changed, neither of them a weaker conclusion. A candidate that compiles
  to the base's own bytes (`base_binary_sha256 == candidate_binary_sha256`) cannot change a recorded case — a case runs the binary in a
  seat built from that binary and reads nothing else, not the candidate's tree — so the corpus is no longer replayed against it: the
  report says `status: "same-binary"` and names the sha it compared, and a candidate that declares an expected case change such a build
  cannot make is now refused, where the replay used to pass it. When the corpus *is* replayed, its cases run several at a time
  (`HARNESS_GOLDEN_JOBS`, else `HARNESS_RESOURCE_JOBS`, else the machine's cores, at most 8); each case already copied the seat into a
  scratch root of its own, so the workers share nothing. 528 cases fell from 71 s to 17 s, the same 528 of 528 and the same verdict.
  The `rsi012` part, the slowest in `make verify`, fell from 248 s to 113 s on the same tree and machine. A killed run no longer costs
  the next one: choosing the scratch root now removes the worlds of reverify processes that are gone — a world holds an exported tree
  and a target directory, and a full disk failed later runs as `cargo build failed` for no reason of their own — and removes the probe
  directory that every run used to leave behind in `/tmp`.

- **A defect or an outage is seen in your words, not only in the title an agent gives it.** In real sessions "the count is
  wrong, please fix it" became "Count orders regardless of capitals", and "the page is down for the whole office" became
  "Restore the page": nothing asked to see the defect fail first, and the outage closed with no timeline. Now the message a
  task comes from is read too. A defect it reports is kept on the task, and `harness task new` says what to run before the
  first change. Harm that is going on is pointed at in one line; whoever reads the message decides whether it is an
  incident (→ [basics](docs/fundamentals.md#fixing-a-defect)).

- **`harness timeline` reads access logs and old syslog as they are (M7).** nginx's and Apache's `[10/Jan/2027:09:41:00 +0800]`
  imports unchanged. The BSD syslog form `Jan 10 09:41:00` needs `--zone`, as any time without one does, and takes the year the file was
  last written, which the note under the table names.

- **Strong or weak is read from the code, the chain says where it stops, and a path can owe a chain without owing a
  dependency question (Refs [#187](https://github.com/Danceiny/harness/issues/187)).** A dependency is weak when
  something on the way from the entry to the call catches its failure and the request still answers, strong when
  nothing does; the guard may be a file above the call, so strength belongs to the way through the code.
  `harness chain --from` fills the cell from Python and names the handler; `harness chain --against
  <file.py>:<function>` reads the code and names every row whose strength it contradicts, every hop the code has and
  the table does not, and every place it could not follow. A handler naming only the project's own error class
  answers `unknown` with that handler, rather than guess. A table whose hops hang off two callers is a break and is
  named instead of summed over; where the trace stops, the section carries `Not followed: <what> — <who knows>`, and
  a line with nobody named is a finding. `[core] chain = [...]` declares paths that owe a call chain and no
  dependency question (H7), inside the table the contract already protects: taking a glob out is `core chain path
  <glob> removed` and holds until the human agrees. Run over this repository's own Python — 170 files that import a
  client, 4099 entry points, 2257 hops — the sweep found and this change fixes two reader defects: a parameter named
  like an imported module was read as the module (290 false HTTP hops), and a handler for the project's error class
  was read as catching anything.

- **A waiver above the ladder's lowest class must say when the item comes back (M10, Refs #14).** `harness dod waive` refused only an
  expiry in the past; one left out was a waiver forever, which is the requirement deleted with nobody saying so. Above the project's
  `[priority] ladder` lowest class (`hygiene` by default) `--until` is now required, and leaving `--because` out does not buy the date
  off: the task's own severity answers for the waiver when the flag does not, without being written onto the item, so a plain waiver's
  record and its lines in the brief and the handoff are byte for byte what they were. The refusal names both roads — a date, or
  `harness dod rm` for a requirement that does not apply here at all. What happens at the expiry is unchanged and now stated: the item
  re-opens as a failure, `harness done` is refused naming the expiry, and one follow-up task exists. Renewal is no longer free: moving
  an expiry later is counted on the item (pulling it in stays free), the first renewal needs nobody's word, from the second the human
  decides (`harness dod waive --said M-…`), and from the third `harness retro --hygiene` asks for the decision by name rather than
  letting a waiver be renewed without end. All of it is covered through the real binary, the human's word included: a test can now
  speak as the human by driving the agent tool's prompt hook, which logs the message under the source `prompt` — the source
  `--said` accepts, where a summary an agent wrote (`manual`) is refused. The M10 page keeps its status, `partial`: no real
  waiver of this repository has been renewed.

- **A gate in parts is timed too (A9).** The warning that the least checks take longer than is left now counts a gate in parts by the
  parts this tree leaves to run, chosen as the gate chooses them, where before no gate in parts was ever warned about.

- Documentation checks now cover examples and integration guides and flag one-sided edits in pull requests.

- **A tool without hooks can read and add memory over MCP.** `harness mcp serve`, built into the binary, offers the brief, a search of
  memory and lessons, and adding a candidate. It confirms nothing and approves nothing. Not yet run in a live agent tool.
- **The 30% that caps further checks was measured, and this repository cannot validate it (Refs #14).** `clock::CHECKS_SHARE`
  is read only by `checks_cap` and changes behaviour in one place, `tasks::further_item`: the wall clock a `further = true`
  check may take, `min(the mode's limit, 30% of the time left plus what is spent)`. It is a time budget, not a share of
  tests, of code, or of the gate's parts. This repository declares no such check, no `[risk.*]` path, no `[time.*]` number
  and no task record with a deadline, so the constant has never bound a run of this gate: the figure stays the time-sense
  playbook's rather than being swapped for another with no basis. Measured instead: the share is the binding term on 83% of
  blitz's range of time left, 50% of sprint's and about none of deep's, and never without a deadline; `make verify` costs
  396 s of wall clock over 109 parts, whose longest alone is 261 s; and replayed through the product's own globs, 95.9% of
  294 merged pull requests and 89.8% of the 498 commits since `03637275` make every part stale and run the whole gate, so
  the parts spare 3.3-10.2% of changes. Method, scripts, sample and results: `experiments/m2-checks-share/`. Both M2 pages
  carry the basis and the two open questions it leaves, and a documentation test now holds both editions to the constant.
- **Two machines of yours keep the same memory and lessons over the local network.** `harness peer pair` and `harness peer join`,
  once, in your own terminals; then `harness peer serve`, or `harness peer sync`. No server, the link is encrypted, and an
  unpaired machine is given nothing. Tested between two homes on one machine, not yet between two real ones.
- **A gate waiting in line no longer fights for the queue's lock, or fails because of it.** Every waiting `make verify` or
  `harness verify` used to rewrite the queue file under its lock five times a second, and one that could not get the
  lock for 15 seconds ended with `another harness process holds …gate-slots.json.lock` before a single test ran. A
  waiting gate now looks without the lock and writes a heartbeat every 20 seconds: on a busy 14-core Mac the lock was
  taken 1% of the time instead of 85% with three gates in line, and 4% instead of 94% with twelve. A busy lock means
  waiting longer; after 90 seconds of it the gate stops and names the lock
  (→ [architecture](docs/architecture.md#heavy-gates-take-a-place-slot)).
- **A slow `harness exchange sync` no longer fails the next one, or holds up whoever shares something.** A sync used to
  hold the lock of `exchange.json` through every call of git, those that wait for the network included. A second sync on
  the same machine ended after 15 seconds with `another harness process holds …exchange.json.lock`, and so did a
  `harness memory share`. Git now works under a lock of its own, and the state file's is taken only to change it. With
  four syncs at once on a busy 14-core Mac, and half a second added to every call of git, it was taken 1.5% of the time
  instead of 99%, and all four finished where two or three used to fail. A sync that finds another one at work says that
  it waits; after ten minutes it stops and names the lock
  (→ [architecture](docs/architecture.md#the-exchanges-checkout-and-its-state-file-have-a-lock-each)).
- **A job in line for `harness resource run` no longer fails because a lock is busy.** Every waiting job used to take the
  queue's lock up to fifty times a second, only to look, and had to wait for whoever was sampling the host's pressure,
  which takes a second or two on a busy Mac. After 15 seconds without one of the two locks it ended with
  `another harness process holds …pressure.json.lock`, and its command never ran. A waiting job now looks without a lock,
  and goes by the last sample while another one is taken. With twelve jobs in line on a busy 14-core Mac, and a second
  added to every sample, all of them ran where ten used to fail. The queue's lock was taken 0% of the time instead of
  11% to 19%. A busy lock means waiting longer; after 90 seconds of it the job stops and names the lock
  (→ [architecture](docs/architecture.md#a-job-in-line-for-a-host-slot-looks-without-a-lock)).
- **The hook before a tool call, the brief and a verdict ask git each question once.** On a busy machine starting git
  takes far longer than what git then does, and harness put the same question to it again and again: where the top of
  the repository is, up to ten times in one command. By git's own record, in a project that declares core paths, risk
  levels and owners, `harness brief` starts git 19 times instead of 74, `harness dod check --no-run` 19 instead of 75,
  the hook before `git push` 16 instead of 26, and the hook before `ls -la` once instead of 3 times. Before and after,
  started at the same moment on a busy 14-core Mac: the hook before `ls -la` went from 0.17 s to 0.09 s, the hook before
  `git push` from 2.0 s to 1.5 s, `harness brief` from 4.7 s to 2.1 s, and `harness dod check --no-run` from 4.4 s to
  2.5 s. What each of them prints has not changed. `HEAD`, the index and the files are asked about again as soon as
  harness has run anything that may have changed them, and a test holds how often each starts git
  (→ [architecture](docs/architecture.md#one-binary-no-interpreter)).
- **On a Mac, harness waits about a quarter as long for git.** `/usr/bin/git` there is Apple's forwarder, which looks up
  the real git and then starts it: two program starts in every call, and every hook makes two or three calls. harness
  now starts the git that `xcrun --find git` names, unless `PATH` has another one before `/usr/bin`. What a task changed
  is also read through one git process, where every changed file used to cost at least one. Before and after at the
  same moment, on a 14-core Mac that was running the full test suite: the hook before `ls -la` went from 3.3 s to 0.9 s,
  `harness queue status` from 2.9 s to 0.8 s, and `harness dod check --no-run` with 20 changed test files from 101 s to
  23 s (→ [architecture](docs/architecture.md#one-binary-no-interpreter)).

## [0.2.16] - 2026-12-28
- New follow-ups survive a busy receipt writer. Session start retries pending refreshes with the original delivery ID. (Refs #528)
- **Follow up on an earlier answer ([#529](https://github.com/Danceiny/harness/pull/529)).** The [follow-up guide](docs/followup.md) shows how to expand the original item after a list changes. With a configured adapter, a current-status question can queue a fresh check. The [delivery guide](docs/followup-worker.md) distinguishes an accepted update from one the reader saw.

- **harness can write down what you corrected, once you switch it on.** `harness memory auto on`, in your own terminal, is off by default.
  A message triaged as personal feedback, and a check of the task or project that failed before it passed, become candidates
  (`harness memory candidates`). A session is shown them as unconfirmed. One that comes back, or one you confirm, becomes a memory or a lesson.
- **The organization's operations travel with its pack (H1).** A `tools.toml` at the root of the org pack the project pins is read from the
  synced copy and listed by `harness tools` as `organization pack`. `harness packs sync` reviews the contract: approvals a new revision
  adds hold at once, one it drops or rehearses another way is put to the human and holds until then. `harness packs check` checks the file.
- **A task left for someone else names its next step (A5).** `harness task pause` and `harness task block` are refused while the handoff has
  nothing but the placeholder under "## Next steps", and say how to write it: `harness checkpoint -m "<state>" --next "<the first thing to do>"`.
  `harness done` is unchanged. Seven test parts paused or blocked without a step; each writes one now.

- **The brief's count table is held to its own total (Refs #14).** `every_requirement_of_the_brief_has_a_page_that_agrees_with_it`
  checked each area's row against the requirement pages and never read the row that sums them, so a merge
  that left one edition's total behind passed the gate: `0.2.15` shipped with the English table saying 21
  partial and the Chinese one 20. The total is now found by its shape, a whole row in bold, since each
  edition writes the word in its own language and a check looking for `All` cannot see `总计`; a total that
  does not sum, and a table with no total at all, are both named. The checker's own miniature table grew
  the column and the total row it was missing, so it stands for the document it stands in for.

- **A route checkpoint note after repeated same-command failures or a long stretch without a checkpoint (Refs #257).** Each failed tool call now records `command_digest`, a 16-hex SHA-256 of the whitespace-normalized command after credential shapes are redacted (never the raw command or a secret), so three failures of one command group together in the journal. The `post-tool-failure` hook asks for one line with `harness checkpoint -m` — goal, where this branch stands, other routes, `continue` or `park` — as context only, never a refusal: when one command fails 3 times in a row with no file edit in between, or when the time since the last checkpoint exceeds 0.25 of the time left at that checkpoint (floor 30 minutes), configured under `[route]` in `engineer.toml`. A pass of the command or a checkpoint resets the counters; one note per run and per checkpoint. Claude Code's `PostToolUseFailure` hook is wired in `hooks/hooks.json` and `harness integrate claude`. The M3 page moves from advice to partial: no labelled replay of real sessions exists yet, and a first replay over 337 Claude Code transcripts (distinct tool calls only) raised no repeated-command notes.

- **Taking a task up again shows what the human said about it (A8).** `harness task focus` prints the task's messages: what holds for the whole
  task first (a `decision` or `feedback` triaged with `--scope task` or `--scope project`), then the other decisions, then the newest ten of the
  rest, with a count of the older ones. The session brief names what holds in one line. A constraint given fifty messages earlier is the first
  line, where before nothing was shown.

- **Independent reverification replays the base commit's golden corpus against the candidate, and rejects undeclared changes (Refs #259).**
  `harness rsi reverify` now exports `rust/tests/golden/` (`cases/` and `expected/`) from `source.base_sha` with `git archive` — never
  from the candidate's tree — and runs all 527 cases against the candidate binary once per candidate. The candidate declares the cases
  it means to change in `source.expected_changes` (ids or globs); a changed case not declared, a declared case that did not change, or
  a declaration matching no case is a `reject` naming the case ids, and any case that did not run makes the verdict
  `insufficient-evidence`, never `accept`. The report carries a `golden` block with the counts (`same`, `declared_changed`,
  `undeclared_changed`, `declared_unchanged`, `not_run`, `total`), the id lists and the decision; the proposer summary carries the
  counts only. `--candidate-bin <path>` replays the corpus against an external binary instead of the one built from the tree. The
  corpus engine moved into the library (`rust/src/golden.rs`, `replay_corpus`), and `rust/tests/golden.rs` is now a shim over it, so
  the test binary and the product run the same implementation. Keeping a contract check with `harness evolve keep` now requires at
  least one `--quiet` commit where the check stays silent, or `--no-quiet "<why>"` saying why none exists; the reason is journaled
  with the keep.

## [0.2.15] - 2026-12-28

- **Contributing: a table a merge conflicts in is resolved row by row (Refs #14).** `docs/cli.md` and
  `docs/design-brief.md` carry one row per command and per requirement, with counts summarising them;
  keeping both sides of the conflict copies a row both branches edited and leaves the counts disagreeing
  with the rows. A command appearing in more than one table is not a duplicate.

- **The same question about the project contract is asked once, and one answer settles every worktree that waits (#225).**
  In two days one owner got the same sentence 28 times from 13 worktrees of this repository and answered none of them,
  while no task in those worktrees could be closed. There were two causes. A question was named after the whole new
  file, so any other line that changed took it back and asked it again in the same words: that happened to eight of the
  28, each less than two seconds later. It is now named after its own words, so an added check neither repeats a question
  nor reopens one you answered with no; and every sentence says from what to what, which "tripwire `x` changed" did
  not. And every worktree told the human by itself. Requests are still filed and spent
  per checkout, so a worktree is held up by its own question only; but identical ones that wait together are told once
  and shown once in `harness auth list`, the brief, the board and the apps, and your yes or no settles all that wait at
  that moment. One that asks later is a new question. Replayed on those 28 requests, three messages take the place of
  36. This replaces the rule of 2026-12-22 that an answer counts for one checkout only. Pushes, messages, red lines and
  whatever is asked during a change freeze stay as they were: asked twice, they are two decisions. The question also
  says what waiting holds up, and lists every change when its one line cuts them short. The first look after the
  update asks once more, under the new name, what is waiting, what you refused in the last thirty days, and what you
  approved but no worktree has used yet (→ [authorization](docs/authorization.md#answering)).

- **`harness retro --hygiene` finds approvals nobody answers.** When at least five were asked for and fewer than one in
  five got an answer, it says how many lapsed, were taken back or still wait, and which question was filed most often in
  the same words. The audit used to report nothing while such a queue ran idle
  (→ [principles](docs/principles.md)).

- **Experiments: a method pack crosses two organizations and two simulated execution endpoints; the target organization decides (Refs #160).** `experiments/org-x2/` exports a versioned, digest-checked method pack from organization A (a second review is required before publishing) and imports it into organization B (the owner publishes directly). The pack's rule is offered disabled by default and `auto_applied_on_import` is empty; A's hard-coded specials stay under `source-specials/` for provenance and are never installed or staged, and enabling a rule needs the target's own local policy. Two scripted agent-runner stand-ins (`alpha` through `harness x publish`, `beta` through `harness prove -- sh scripts/publish.sh`) run the same work; the second real endpoint is marked `unverified`. Compared with configuring the rule from zero by hand, import is estimated cheaper in human minutes for both organizations (A 30 → 20, B 25 → 15); A's original arm misses all 9 violations while the cold and imported arms miss none and false-block none, B's three arms miss and false-block none, and A's special applied as-is would false-block 6/6 legitimate B deliveries. One adoption, one rejection and one rollback keep B's local rule and pre-existing grant; the rollback restores the prior state digest, the loosened contract asks the owner, and the old behaviour returns after the approval. An offline experiment only: no product Rust behaviour changed, 0 model calls (→ [ORG-X2](experiments/org-x2/README.md)).

- **Global work is scheduled by actual damage and readiness (Refs #423).** `experiments/rec-05/` decides,

- **Owner areas are contract terms and the owner map is checked cell by cell with positions (#258).** Removing or changing an `[[owners.area]]` (its owner or its globs) keeps the accepted area in force beside the new one and files one contract request; adding an area applies at once and asks nothing; one owner named by two areas counts once, so its change is still one crossing. The `owners` item fails on any blank cell, bare `unknown` or owner cell left blank, naming the row (from 1 below the header) and column; `unknown: ask finance` passes. Only a table is a map: the code comment no longer claims a list is read. A project with no areas is unchanged. Tests: `rust/tests/owners.rs`, `handoff::tests::every_open_owner_map_cell_is_named_with_its_row_and_a_bare_unknown_is_open`, `contract::tests::every_change_to_an_area_or_its_removal_keeps_the_old_one_and_asks_once`.

- `harness judge` starts its shared half-second Git budget at the first Git query. Reading other records before that query no longer costs the page its file and owner facts.

- `harness doctor` now checks the exact Codex hook entries for chat approvals, tool checks and stopping (#486). Trusting a different command under the same event no longer hides a missing or disabled harness entry.

- **What `docker compose up -d` starts in a session is given back (H3).** It prints no ids, so it used to be named as not registered. Now
  compose is asked which containers the project of the command's directory has, and the engine when and where each was made: those made there
  after the session began are registered and given back with it, and the project's older containers stay, named. Against real docker compose this
  first removed a container made in the same second as the session's start but before it; the start is written to the second, so a container now
  has to be a second younger.

- **What a session starts is reclaimed with real docker, a real browser and real node processes, in CI (H3).** `experiments/h3-live/` runs a
  session under a stand-in for the agent that starts a detached container and a server, then ends or is killed; and one that starts a headless
  browser, `node --watch` and a dev server that forks a worker. Everything the session started is gone afterwards, the browser's 14 processes
  included, and a container and a dev server started outside it still run. CI runs the three on its Linux runner after `make verify`. No live
  agent tool session has been run; `live-claude.sh` is ready for one. No product behaviour changed (→ [h3-live](experiments/h3-live/README.md)).

- **A formal check passes only when a broken variant violates a property, and any legal model name parses (#264).** `harness formal init <name>` now writes a model whose TLA+ module name matches its file name (hyphens become underscores; a leading digit or TLA+ keyword gets an `m_` prefix), a `<module>_broken.tla` variant that must fail its property, a `<module>.cfg` naming `INVARIANT Bound`, and a README. `harness formal check` refuses a config with no invariant or property before TLC runs, treats a parse error (exit 150/151 or a parse/semantic message) as a failure rather than a violation, and passes only when the model holds and the broken variant violates a property. The intake suggestion matches whole words, so "trace view" no longer triggers it while "race condition" does. The authorization request lifecycle is modelled in `.harness/formal/authorization-request/` and checked under a pinned TLC 2.19 in a separate CI job (`formal`). A stalled agent separately checks that the real runner enforces a one-second deadline and counts the timeout as an attempt.

- **The comment scanner judges whole comments against the whole statement below, and `comments apply` is a review (Refs #263).** `harness comments scan` now reads a comment as one unit (a continuation line joins it whatever its indentation; a blank comment line does not split it) and compares it with the whole statement below (brackets open, continuation marks), so the first line of a two-line reason comment is no longer deleted; strings, here-documents, YAML block scalars, triple quotes and Markdown headings are skipped. `harness comments apply` refuses the session that wrote the comments (exit 4) — another agent session or the human runs it — and records every removed comment's text and digest in the project's comments ledger. New `harness comments keep <file> <line> --because`, `harness comments replace <file> <line> --check "<cmd with {path}>" --bad <bad> --good <good>` (refused unless the check fails on the bad sample and passes on the good one), `harness comments report`, and `harness comments score <samples.json>`. On the 55-comment labelled sample (`rust/tests/fixtures/comments/labelled.json`) precision is 1.000 and recall 0.368 (7 of 19). `rust/tests/poteto_smoke.sh` now runs in `make verify` through `rust/tests/poteto_smoke.rs`.

- **Forks can depend on each other, bind to their checkout, and hold the parent open (#261).** `harness task fork --after <fork-id>` (or `harness task needs` on a fork) orders a part after sibling forks; a link that would close a circle is refused and the circle is named. A fork whose dependencies are not done yet does not take focus, is not offered by the queue or the board's next pick, and the board prints `waiting for: …`. A parent with any open fork gains a `forks` DoD item that fails and names each open fork; a fork is settled by `done`, or by `harness task cancel <fork> --why "<reason>"` (the reason is written into the parent's handoff; cancelling without one does not settle it). Taken up in another worktree of the same repository, a fork binds to that checkout (`root`, `branch`, `checkout`, baselines) and its change is measured and checked there. `harness task export <parent> --with-forks` carries unfinished forks with their handoffs, asks and evidence, and `harness task import` places them in the receiving home, printing the next ready part. Tasks without forks behave as before (no `forks` item, no `forks` field on the wire).

- **A gate or check run keeps the artifacts the project declares, and evidence is kept at least 100 days (Refs #265).** `[evidence] artifacts` in `.harness/project.toml` lists globs from the repository's root (`**` spans directories, `*` stays inside one, `!` in front leaves files out). After a recorded gate or check run, files matching one that were written during the run (mtime at or after the run began) are copied into the record's `artifacts/` without `--artifact`; a file already there before the run is not taken for this run's artifact and is not listed. A declared file over 64 MB, or declared files of one run over 256 MB in total, go to `artifacts_not_kept` with the reason. Adding a path takes effect at once; taking a path off the list is a weakening of the accepted contract and asks the human, and the accepted paths stay in force until they agree. The retention floor is now 100 days because three calendar months can last 92; an `engineer.toml` that writes `evidence_days = 90` (or any value below 100) is raised in place to 100 with every other line kept, journaled as `retention.raised`, noted on stderr and shown by `harness doctor` (→ [concepts](docs/concepts.md#evidence), [configuration](docs/configuration.md#projecttoml)).

- **Organization packs at a pinned version: sync, check, create, and the brief and doctor use them (Refs #272).**
  `harness packs sync` fetches `[packs] remote` at `[packs] rev` into the engineer home under
  `packs/org/<project-id>/<rev>/`, drops `.git` and makes the tree read-only; a second sync or one run offline reuses
  the cached copy and says so, and a failed sync fails only that command — `harness brief` still prints the task with
  a one-line note and `harness doctor` reports the pin as not synced. `harness packs list` and `show` read the pinned
  copy; `harness packs check` validates `manifest.toml` and every body (unique ids, kind, scope and path agree with the
  content, front matter agrees, bindings 5–9 on custom domains, no orphans) and refuses any authority table, key or
  file — an org pack is content only and can never loosen authorization. `harness packs new` creates a minimal pack
  from the shipped templates that passes the same check. `harness doctor` reports whether the pinned copy is synced,
  the manifest valid and the declared ids resolved; the brief loads the packs named by `[domains].ids` and
  `[stacks].ids` (a custom domain with the shared domains it extends) as optional lines inside `[brief] max_chars`.
  Both #28 drafts (`experiments/org-01/drafts/`) pass the check, sync from a local git remote and load in the brief
  (`rust/tests/org_packs_272.rs`, offline). Docs: data-organization, meta-harness, org-layers, org, cli, configuration,
  methodology, enterprise-stack (EN + zh-CN); `rust/command-line.txt` regenerated.

- **Hooks take about 2 ms less on every tool call (Refs #81).** A `pre-tool` hook for `ls -la` goes from 7.2 ms to 5.0 ms, one for `git status` or
  `git push` from 8.1 and 11.1 ms to 5.0 and 8.0 ms, on a four-core Linux machine. A built-in rule whose pattern needs a word the command does not have is ruled out before the
  pattern is compiled, and a few small expressions every hook compiled are plain code now. 2,518 commands and 261 tool names got the same
  answer from the old binary and the new one ([record](experiments/81-moonbit-ceiling/skipped.txt)).

- **A toolchain that fails twice is learned as a declaration, and the stop gate wants the two runs (Refs #262, M14).**
  Two recorded runs whose output says a command was not found (`sh: protoc: command not found`, exit 127) or that a
  toolchain's version is too low (`go: go.mod requires go >= 1.22 …`, `requires rustc 1.85 or newer`, …) now become a
  `[[toolchain]]` candidate in `harness evolve list` (`--kind toolchain`) and the research queue, naming the toolchain,
  the version constraint and both run ids. `harness evolve keep` (with the human's yes) writes the entry with
  `learned_from`, `harness evolve revert` puts it down and the same evidence is not proposed again; `harness tool
  declare --name … [--need …] --runs … --runs …` declares it directly. It only declares — nothing is installed — and
  the brief, `harness doctor` and the generated `check` script then say what this machine lacks. The stop gate no
  longer accepts a mere write to `.harness/tools.toml`: a tool change must name both runs (`harness tool change
  --failed … --passed … --what … [--file …]`, whose named file moved after the failing run), a learned step or
  toolchain (`learned_from`), or a note. This repository now has its own `.harness/tools.toml` and CI runs the
  generated `.harness/tools/check` script before `make verify` (→ [M14](docs/requirements/M14-learned-toolchain.md),
  [configuration](docs/configuration.md)).

- **Text quoted in a notice of the agent tool cannot keep your words out of the inbox.** It could close its `<system-reminder>` and open a
  `<task-notification>`; when a real one followed, what you typed between them was taken for part of a notice and never filed. Your words are now
  kept. A notice that itself quotes such a sequence of tags may be filed in part: that is the smaller loss.

## [0.2.14] - 2026-12-28

- **Reclaim older project libraries and test executables separately in idle merged worktrees.** Keep the newest libraries, top-level outputs and application binaries.

- **Experiments: acceptance conditions follow what a delivery contains, not what it calls itself (Refs #424).** `experiments/rec-06/` decides, offline, read-only and on a fixed clock, which conditions a delivery must meet to be accepted: research and review are accepted on recomputable artifacts (a report whose bytes are the output of a command that can be run again, with the expected exit code and output digest), a code change still goes through the full engineering gate the policy names, and a production recovery needs a verification that ran after it, on the same environment and on the restored revision. The content classes come from the artifacts and from the host's own facts, never from the declared type: a delivery that calls itself research and carries a code change is judged as a code change, one whose undeclared change only the host's `git diff` shows is judged as one too, a code change that delivers only a report is refused, and a missing or unknown type is refused by name. 25 samples (5 accepted, 19 refused, 1 not judged) pin 20 failing counterexamples, and 126 tests cover every branch, the screen of recompute commands (no shell strings, no inline code, no programs that prove nothing, no reading the artifact back), the gate and recovery evidence, the fixed clock, read-only, and a real git repository observed for the facts; `rust/tests/rec_06.rs` runs it in `make verify`. No product behaviour changed (→ [REC-06](experiments/rec-06/README.md)).

- **A lost executor alerts first and is taken over only after its exit is confirmed; `experiments/rec-08/` holds the classifier and watchdog (Refs #503).** One execution instance is classified from real signals — pid liveness, the lane record's standing and update time, Claude Code's `result.is_error`, the exit code, the last progress moment — as normal completion, explicit error, process dead, long no progress, or still running. Delivery is proven only by a passed check, a recorded delivery or a `done` lane standing, so a worker that only makes tool calls is never called done, and exit 0 without delivery is lost work. Each lost execution instance alerts once (deduplicated across repeats and across a restarted watchdog loading its persistent event log), then waits the backoff for its generation; only when the old process is confirmed ended and the generation budget has room is the same work item handed to the next generation, carrying a redacted allow-listed record of the previous round. A live pid, an unconfirmed exit, a human stop or an exhausted budget escalates and never preempts; at most one generation may write. Prompt text and credentials never reach an alert, event, carried record or notify payload. 33 synthetic counterexamples, 11 real historical failure episodes replayed in two readings (comments only: 11 escalations, 0 takeovers; host-confirmed exits: 16 takeovers across 11 items), 10 isolated real child-process checks, 88 tests and the pure Rust mirror in `rust/src/liveness.rs` held to the Python model by `cargo test --test rec_08`; no product command changed (→ [REC-08](experiments/rec-08/README.md)).
- The scripted comparison tests allow time for the full verification gate on busy machines (#495). A stalled agent separately checks that the real runner enforces a one-second deadline and counts the timeout as an attempt.
- **A cross-task block is connected to the ask that carries it and to the recheck its deadline owes (Refs #422).**
  `experiments/rec-04/` decides, offline, read-only and on a fixed clock, what a block owes: the host declares who blocks a task,
  which material it lacks, the deadline and the escalation path, and the report asks the blocking party once per material — one ask
  shared by every task that waits for it — withholds every nudge before the deadline and records it, owes exactly one recheck after
  it to the first step of the path, and queues the task again only when every material has arrived from that party. Material of the
  same name from another party unblocks nothing; a task blocked again before it ran loses its pending requeue, and the second
  recheck of a task carries `#2` so a host that deduplicates on the key does not drop it. A block that names no escalation path is
  not refused — refusing it would leave the task looking unblocked — it holds the task, is named as a defect, and still owes its
  recheck. An event out of order, repeated, malformed or naming a block the stream never carried is refused and changes nothing;
  a missing sequence number can only delay a release, never cause one. 12 fixtures (3 synthetic, 9 counterexamples) and 59 tests,
  with 25 deliberately broken implementations each caught by them; no product code changed (→ [REC-04](experiments/rec-04/README.md)).

## [0.2.13] - 2026-12-27

- **A delivery is recommended complete only when five proofs are on record, and a rollback voids them without losing the history (#421).** `experiments/rec-03/` replays an ordered, append-only event stream offline, read-only and on a pinned clock, and decides the delivery stage from the business result: implemented, merged, deployed, every required scenario verified, and an outcome credential such as an order number or a receipt digest — each bound to the commit in force, so a proof about an older commit never counts. Missing any one of them names what is missing and what blocks each stage, and recommends nothing. A rollback clears all five and retires the commit, so it cannot be proved again, while the audit keeps every event with the verdict it was given at the time; a later scenario run that fails takes the verification away, and with it the credential read on the strength of it. A stream that lost a position, ran backwards or carries two events at one position is refused whole, because a gap may hide a rollback; a re-delivered event is refused alone and moves no verdict, which is what makes a replay idempotent. Action keys are a function of an event's own content and are recomputed rather than trusted. 21 synthetic streams and 50 tests, wired into `make verify` by `rust/tests/rec_03.rs`; every sample is synthetic and no product code is touched.
- **A claim on a work item is a lease with a deadline, and `experiments/rec-07/` holds the protocol and the judge for it (Refs #427).** One canonical, versioned event stream per work item — the same records in issue comments, PR comments, shared files and local mirrors — read in the host's order by a pure function: valid until the claim's own timeout, then a bounded check, then claimable again by a higher generation; an open pull request has to be continued, and an old executor is refused every act with its old generation. 46 counterexamples and a replay of 84 real claim histories (desensitized) come with it, and `cargo test --test rec_07` runs them in `make verify`. No product command changed: the host that owns a write still has to check the generation itself.
- **The test that a hung child is not waited for past its deadline reads the poll, not the clock (#478).** It
  asserted that a 1 ms budget cost under 5 ms more than a budget of nothing, which holds only while the machine is
  quiet: on one that is saturated, scheduling delay pushes even the quickest of twenty runs past 5 ms, and the gate
  goes red for a product that did not change. The poll now hands every sleep to the test, which reads what it was
  asked for: never more than the step it is on, and never past the deadline.
- **Review contract changes in the current client (#486).** The registered Codex form shows
  the full changes from the requesting checkout. Codex and Claude Code also accept a standalone
  chat decision. A stale change cannot be approved. Stop distinguishes past waits from current
  ones and asks about independent work that can proceed while approval is pending.
- **Keep measurements with a pull request.** `harness report --pr` prints a Before / After section and `harness report lint --pr body.md` checks the fields.

- **Wait for each test browser to start (#104).** Browser launches in different worktrees could
  share a startup file and report success before the second profile existed. Each launch now
  waits for its own process to write its state.
- **Stop checks why the agent is handing work back (#484).** A request for the user to run a command,
  an unsupported wait for approval or an offer to continue later can now trigger a check even without
  a success claim. The agent is asked to verify the result, check its authority and do what it can.
  A retry that merely rephrases the answer still faces the same check, within the usual stop limits.
- **A task that names no layer is asked for the words of its evidence, as `module` is (#433).** Creating a task without
  `--layer` was the most common way to create one, and also the one that asked for the least: an empty layer ranked as
  `task` (P5), the one rung whose attestations may cite a passing run without saying where in the run the item shows. An
  agent filing its own tasks got the weakest setting by default, and nothing in the flow said so. The quote is now asked
  of a task that names no layer and of every layer from `module` (P6) up; only a task that says `--layer task` is not
  asked. Tasks recorded before layers existed carry no `layer` and are asked like the rest, so nothing has to be
  migrated; the brief, the archive and the basics asked by layer still read an empty layer as `task`
  (→ [sign-off](docs/fundamentals.md#signing-off)).
- **A command that ends without reading its input no longer ends harness with it on macOS (#450).** Since the bridge and mirror
  payloads are written on a thread of their own, a task recall or mirror command that ended early killed `harness done`, or
  whatever else had started it, by SIGPIPE. The write held the signal back on its own thread, which is enough on Linux;
  macOS gives it to the process, and any other thread took it. The pipe raises none there now. The macOS check had been red on
  every pull request since that change.
- **Two ways a check lies about what it covered, written down.** A test whose name states a condition it never reads back can fail, but not along the path it names; a count of zero can mean the search never looked. One is a check in the testing ladder, the other an anti-pattern where a claim is checked (→ [testing](rust/data/playbooks/testing.md), [verifiable environment](rust/data/playbooks/verifiable-environment.md)).
- **Read inputs once when a focused check falls back.** If an input probe fails, `harness verify --part` runs the whole gate with that same unknown input, without repeating the probe or caching the result.

- **Projects live in the engineer home: a project registry, a current project, and commands that work
  outside a repository (Refs #327).** The engineer and the board are machine-level and span repositories; a
  project is a place the engineer works, not a precondition. `harness init` now registers the repository in
  `~/.harness/engineers/<name>/projects.json` (`harness.projects/v1`: id, name, absolute roots, last seen,
  mode 600, written under a lock). New `harness project list|add|remove|use|current` (`project list --json`
  includes state directories under `projects/` that are not registered; `remove` keeps state) and a global
  `--project <id>` before the command. Resolution order: `HARNESS_PROJECT`/`-C` > `--project <id>` > the
  repository the working directory is in > the current project (when its root exists) > none. Read commands
  (`evidence list [--all]`, `evidence show`, `lane list [--all]`, `brief`, `board`, `task list`,
  `memory list`, `record`, `retro`) work from `$HOME` with the current project and say when there is none;
  code-tree commands (`verify`, `prove`, `delegate`, `lane start`, `x`, …) still need a project and point at
  `harness project use <id>` / `--project <id>`. `harness integrate` outside a repository now wires the
  user-scope tools and skips the project-only `dsh` with a reason instead of failing the whole command;
  explicit `--scope project|local` without a project keeps the original error. Hooks are unchanged and stay
  silent outside an adopted repository. Docs: concepts, integrations, cli, configuration (EN + zh-CN).
- **A refusal over a quote from a run that was set aside names the run, where the words are, and why (#435).** The
  words `--quote` names were searched only across the runs that passed, so `harness dod attest` answered a quote taken
  from a set-aside run's own sealed output with "“…” is in none of what is cited" — a message about a quoting
  mistake that did not exist, while the real cause went unsaid. A session recording a deliberately red proof was sent
  hunting for a mistake in a string that stood, byte for byte, in the evidence's own log. The refusal now names the
  run and what set it aside — it did not pass, its output was omitted, it ran before the task existed, or its exit
  code proves nothing — and says which side of that run holds the words, its command or its output. A run that did
  not pass is named with its command and its exit code, or that it timed out, and the runs that passed without showing
  the words are accounted for after it. Where the words are in nothing at all the runs are still named first, and the
  quote is reported as matching none of what is cited. A failed run still supports nothing, and one named beside a
  passing run that shows the words is accepted as before. With no quote at all, the same id, command and exit code
  appear where a refusal lists what is wrong with the evidence
  (→ [signing off](docs/fundamentals.md#signing-off)).
- **A run that only wraps a program proving nothing is read as that program (#459).** `harness prove -- sh -c 'true
  # <a test name>'` passed, wrote a 0-byte `output.log`, and carried the words of the quote in its own command line,
  so an attestation quoting that test name was accepted — resting on nothing that was observed. The reader already
  saw the program inside, handing back `["sh", "true"]`; what hid it is that the carrier is a segment of its own and
  is not among the programs whose exit code says nothing, so the run counted as work. A carrier is now set aside and
  what it carries is read, which also covers `bash -c ':'`, `sh -c 'exit 0'` and `ssh host 'true'`. A carrier with
  nothing inside it, `sh build.sh`, runs a script this cannot read and still stands, as does one handed real work,
  `sh -c 'make verify'`. Searching the command itself is unchanged: it is the documented contract
  (→ [signing off](docs/fundamentals.md#signing-off)).
- **`make verify` now checks formatting, and says which files it is not checking (#432).** The gate said nothing about
  format, and nothing in the repository recorded that the crate is formatted with rustfmt's defaults — a decision f5278adc
  had already made and acted on, in a commit message. So `cargo fmt`, the first thing many contributors run, rewrote
  **206 of 249 files** (5,080 hunks, 41,095 lines added) and the gate called it green: reformatting changes no behaviour, so
  no test can see it, and with several branches open that diff conflicts with all of them and with nothing to resolve.
  Three of the five files f5278adc hand-formatted had drifted back within eight days. The new `fmt` part is a ratchet, not
  a sweep: `scripts/fmt-debt.txt` holds the 206 files that are not formatted yet, and the part is red for any unformatted
  file that is *not* on that list — one just added, or one that was clean and drifted. It costs about 6 s beside parts that
  run for minutes, needs nothing built, and refuses to report a clean tree when rustfmt is missing or its output stops
  parsing. `rust/rustfmt.toml` records the decision where a tool reads it; it states `edition`, without which a bare
  `rustfmt src/lib.rs` assumes 2015 and calls three files clean that the gate calls unformatted. Paying the 206 down is a
  coordinated whole-tree change and is **not** in this one: no `rust/src/*.rs` file is touched here. Measured: no
  `max_width` fits this tree better than the default — 100 leaves 206 files unformatted, 160 leaves 243 — so there is no
  configuration that records the tree as it stands (→ [Formatting](CONTRIBUTING.md#formatting)).
- **`harness review` no longer counts the upstream work a branch merged in as the task's own change (#443).** The change was read from
  the commit the task began at whenever that reached further back than the branch point, so every commit a branch took in from the default
  branch to stay current — which is what the gate asks for each time main moves — sat inside the task's diff. In a reproduction where main
  gained two files while the task changed one, `harness review -t` reported **3 files** and quoted the other commits' subjects under
  "What the author says"; it now reports 1. The branch point holds while it still has distance from `HEAD` to show the change over, and
  the commit the task began at is kept for the default branch, where the branch point sits on `HEAD` and shows nothing. The same base
  scopes the `reviewed` acceptance item, `harness report`'s diffstat and how risk reads a change, so all of them stop counting other
  people's files. A benchmark recorded at the task's starting commit no longer serves as the "before" run once the branch has merged the
  default branch: `harness verify` asks for a fresh one rather than compare across somebody else's work.
- **A bridge or mirror command that does not read what harness writes it no longer outlasts its timeout (#450).** Both budgets were
  taken and then blocked past: the request was written to the child on the thread that watches the clock, ahead of the loop that reads it, so a
  command that never read its stdin filled the pipe buffer and the write waited for the child to end whenever it liked. Measured against a child
  that sleeps 10 s under a 1 s budget: `[task_recall]` took 10 s and returned `Ok` with no timeout reported, and now ends it in 1 s. `[mirror]`
  had both of its waits ahead of the deadline — that write, and a read of the child's stderr to an end only the child's exit brings — so a mirror
  command that never exited hung the send for as long as it liked (10 s under the same 1 s budget, reported as `Ok`), and one that never read the
  payload reported `Broken pipe` rather than a timeout. The payload now goes to a feeder thread and each stream is drained on one of its own, so
  the poll that reads the clock is the only wait left on it. That also stops a bridge being killed for a timeout its own answer caused: a reply
  larger than one pipeful (64 KiB) blocked in the bridge's own write and so never exited, because harness read the reply only once it had.
- **Acceptance resumes on its own once cross-repository dependencies are ready (#419, `experiments/rec-01/`).** Nothing followed a delivery up after its last pull request merged: whether the environment ran the change, and who should accept it, was left to whoever remembered. An ordered event stream now gives a read-only, replayable decision — check the deployments once the last required pull request is merged, dispatch acceptance once the environment runs every required revision — with stable keys (`deploy:<env>:<repo>@<sha>`, `accept:<task>:<rev>`) for the host to deduplicate. An event out of order, repeated, or pointing at something the stream never carried is refused and reported; a rollback, a reverted merge or a later deployment that moves the environment takes the pending acceptance back and keeps the audit. 33 tests and eight fixtures (a two-repository history, two desensitized samples of real merges, five counterexamples); no product code changed.
- **Text quoted in a notice of the agent tool cannot write an approval.** It could close its `<system-reminder>`, write
  `approve R-…` and open another; with the notices taken out, that line was all that was left. A prompt with notices in it
  is now judged as it came: a lone answer counts with notices on one side, and is refused with notices on both, or when it
  is more than one line. The refusal points to your terminal (→ [authorization](docs/authorization.md#answering)).
- **Hooks and authorization checks take a third of the time they did.** A `pre-tool` hook, which runs on every tool call, went
  from about 30 ms to 10 ms on a four-core Linux machine, and `harness auth check` from about 45 ms to 15 ms. harness waited a flat 5 ms for
  each `git`, which ends in under 2 ms: it now looks again after 0.2 ms and backs off to 5 ms. And `fancy-regex` goes from
  0.14 to 0.22, which no longer builds a whole DFA for a pattern that is used once. 2,449 commands got the same answer from both versions.
- **Check one declared part while editing.** `harness verify --part web` reuses matching inputs without turning development checks into verification of the whole project.

- **If you wrote patterns of your own, in a policy or under `[core]`: a flag set inside a group now ends with the group.** `^(ship(?i)) now` used to match
  `ship NOW` and no longer does, so the rule catches less; one turned off inside a group is on again after it, and an `unless` like that exempts more. This comes with the newer `fancy-regex`. `harness doctor` and
  `harness auth policy` name such a rule, and for a `[core]` dependency pattern every changed line counts until it is mended; put the flag at
  the start, as in `(?i)^(ship) now`. A backreference to a group that has not matched yet, or under `(?i)`, may also match differently.
  No rule harness ships is affected.
- **One command of harness was built in MoonBit, and harness stays in Rust (#81).** `report lint` in MoonBit gives the same bytes as
  the Rust one in 12,695 comparisons and less than half the time, and a hook could gain some 2 ms of 10 by estimate. That does not pay for writing
  173k lines again, with a regular expression engine for the rules users write (→ [MoonBit and Rust](docs/moonbit-dual-stack.md#9-built-what-moonbit-gives-and-does-not)).
- **The RSI verifier rebuilds the second arm only when the compiler can see a change (#439).** `make verify`'s longest
  part was `rsi012`, 378 s of 1773 s of part work, and 82–87 % of each of its two pilots was `cargo build` inside
  `harness rsi reverify`: both arms share one target directory, and `build_arm` touched every exported file so cargo
  could never reuse the other arm's binary, so the `harness` crate was compiled **eight times** per gate run for
  candidates whose whole diff is five `.py` and `.json` files under `experiments/rsi-012/shared/`. The fold those
  builds exist to serve costs 1.93 s. The arm built second is still touched, and is then given back the modification
  time of every file whose bytes match the arm already built, so cargo rebuilds it exactly when an input it recorded
  changed. The decision stays cargo's, which is the whole of the correctness argument: a file left alone — bytes
  differing, present in one tree only, or never read — is newer than the first arm's binary and can only force a
  rebuild, so reuse never rests on a hand-kept list of what the compiler reads. Such a list would already be wrong:
  `rust/src` reaches `../../CHANGELOG.md`, `../../install.sh` and `../../data/` through `include_str!`, written with
  interior `..` segments that a prefix test does not catch. Two tests in `rust/tests/rsi_reverify.rs` whose candidates
  change `rust/src/main.rs` are the half of the pair that fails if the reuse is ever wrong — aligning the times without
  touching first reports one sha256 for both arms and flips `accept` to `reject` — and a new test whose candidate
  changes only `README.md` is the half that fails if the reuse stops happening. `rsi012` 245 s → 144 s and the round-2
  pilot 260.4 s → 141.4 s, each measured alone on an idle four-core machine, every verdict unchanged. The direction the
  issue put first — splitting the part so its two pilots run side by side — was measured and is a dead end: they
  already thread (245 s against 499 s under `--test-threads=1`), so the split moves the floor by at most 4.5 % and in
  practice by nothing. `CARGO_INCREMENTAL=1` was measured and is worse (288 s against 260 s)
  (→ [the testing ladder](rust/data/playbooks/testing.md)).
- **`harness auth plan` says when the cap cut the end off a rollback plan (#428).** Each field a human weighs before
  approving a red line is kept to 500 characters, and `util::one_line` takes the **end**, so `--rollback "<the steps>"`
  loses its last steps — and a list of steps is end-weighted by construction: the step that finishes the undo is the last
  one. Driven end to end, which the issue had not been: a 559-character plan was stored cut at `verify t…`, dropping the
  clause that said the undo was complete, and `harness auth plan` reported a plain success. The `…` the cap leaves says
  that something ended, not that harness dropped 59 characters of procedure. The cut is now measured on the text the
  command was given, before the cap shadows it, and named wherever the plan is read: to the asker, who can shorten it,
  and to the human, in the approval notification and `harness auth show`. The cap itself is unchanged and no plan is
  refused — as in #408, the limit may be deliberate and the silence still be the defect
  (→ [authorization](docs/authorization.md#red-lines)).

- **Run independent proofs in parallel.** Repeat `--check` with `harness prove --jobs 2` for concurrent shell commands with separate evidence and ordered receipts. The default is serial.

- **Returning to blocked work.** Both session briefs and `harness brief --resume` show how long the current block has lasted and remind the engineer to check the requested input before unblocking and rerunning the affected check.
- **A command fed on its stdin says how long its budget really was when it was cut off (#442).**
  `integrations::run_with_stdin` formatted its timeout with `timeout.as_secs()`, the expression #434 took out of
  `util::run_timed` for the same reason: every sub-second budget read as "timed out after 0 seconds", describing the
  tightest deadline there is as no deadline at all. It now says `300ms`, `1.5s`, `20s`, and keeps the `timed out after `
  opening, which `upkeep::lockfiles` reads to tell a git call that ran out of time from one that failed. Its one caller
  passes a whole 20 s, so the wrong wording was not reachable from outside the module — the copy of the defect was what
  was live, not its effect. Counting every polling loop under `rust/src/` rather than the nine the issue listed found
  **eleven**: `testbed::provider::exchange` is a tenth production loop, and a bounded wait in a `commands::gates` test a
  non-instance, both below the top-level sweep. Two of the eleven are deliberate exceptions and now say so where they
  live: `evidence::pump_loop` watches a descriptor with `poll(2)`, redacts into the log as it reads, and ends the whole
  process group on the deadline; `rsi_compare::wait_with_timeout` sends output to files, so it has no pipe to drain and
  nothing a surviving grandchild can hold open, and it too kills the group. The remaining copies are not carelessness:
  `util::capture_raw` forces `stdin(Stdio::null())` and `run_timed` is private, so a caller that must write to a child's
  stdin has no shared way to run it under a deadline, and six of the eleven need exactly that.
- **Experiments: a recheck that brings no new evidence is named as one (Refs #420).** `experiments/rec-02/` decides, offline, read-only and on a fixed clock, whether the rounds of one acceptance gap repeat themselves: when the later of two adjacent rounds cites nothing the earlier one did not, the decision carries a `change_strategy` hint naming the gap and the two rounds; a round that brings new evidence starts the count again from itself, a round delivered again is not a round, and a stream out of order or redelivering a round with other content is refused as a whole. Evidence entries must be content digests — a fresh id per run would make every recheck look new. 14 synthetic streams pin 14 failing counterexamples (two rounds alike, one round, reset, three alike, redelivery, out of order, time backwards, conflicting redelivery, fresh ids, interleaved gaps, a subset, resurrected evidence, empty evidence, a gap in the numbering); 59 tests cover every branch, idempotence, the 11 refusal reasons, read-only and the fixed clock, and 23 deliberately broken implementations are each caught by them. One desensitized real history (the harness project's own journal, 2026-12-20 to 26: 218 rounds of 105 gaps) replays to 113 adjacent pairs, 97 of them (85.8%) without new evidence — every one of the 97 recorded nothing between its two rounds, and 46 of them are rechecks of `approvals` and `contract`, items that produce no evidence of their own. A hint only: no gate, no notification, no task or evidence is written, and no product Rust behaviour changed (→ [REC-02](experiments/rec-02/README.md)).
- **`harness evolve keep` keeps nothing without a yes when the check changes another machine.** Since 0.2.12 such a
  request first waits for a plan, and `keep` took only `pending` for unanswered, so it wrote the check into the tool or
  the contract with nobody asked. It now goes on only when the request is approved or granted.
- **`install.sh --source` finds a Rust toolchain that is not on `PATH` (#416).** It looked on `PATH` and in `~/.cargo/bin` only,
  so a machine with Rust from Homebrew's rustup, in `CARGO_HOME`, or only under `~/.rustup/toolchains` was told to install Rust.
  It now looks in those places too, and passes over a cargo that is older than 1.85 or does not run. With no usable one, the
  message says what was found and both ways on: `--release`, which needs no Rust, or installing or repairing Rust.
- **An answer typed alone in the chat counts when the chat client adds its context to it (#404).** `approve R-…` was refused
  because of text the client had added, and the only advice was to send it alone again, which failed the same way.
  It now counts when it is the whole first or last line and the rest is whole context blocks
  (`<environment_context>…</environment_context>`); a file quoted in a block cannot write one. A very long message no
  longer hangs the prompt hook. When an answer does not count, you are shown what stood
  beside it and the way that works whoever wrote it (→ [authorization](docs/authorization.md#answering)).
- **Your answer to a recommendation teaches the next work, with no command to remember.** In real sessions agents asked,
  recommended and waited, and never ran `harness judge take`, so nothing was learned from what you said. Now the
  recommendation of `harness task block --ask` is kept beside the ask, and once it is answered the two come back on work
  like it: what was recommended, and your own words. `harness growth` and `harness retro -t` list them
  (→ [basics](docs/fundamentals.md#taking-a-call)).
- **A round is charged for subagents again (#193).** Claude Code writes a subagent's calls to a file of its own beside the
  session's transcript, and round metering read only the transcript, so those calls were missing from the ledger and from the cap.
  Both are read now, each call once. The report of `harness economics usage` already had them
  (→ [economics](docs/economics.md)).
- **A hung child costs what `util::run_timed` promised, and a sub-second timeout says how long the budget was (#406).**
  The function's own doc comment credited the drain threads with the guarantee — "the streams are drained on helper
  threads while the parent waits, so a hung child costs no more than the timeout" — and the timeout path then **joined
  those very threads**, whose output it discards there. The mechanism the comment named as the reason for the cap was
  the mechanism that broke it. Decomposed before anything was changed, on 4 cores with 40 concurrent callers beside 32
  busy loops: a hung child given 0 ms ran **386.8 ms** past its budget on average over 1600 calls, and of that, joining
  the two drain threads was **256.3 ms (66%)**, starting the child **121.3 ms (31%)**, reaping it 9.2 ms (2%), and the
  5 ms poll sleep **0.0 ms (0%)** — at that budget the loop never sleeps even once. Over 10 000 killed children under
  that load the poll was never more than **19.6 ms** late, average 2.3 ms; the sleep was never the story under load,
  and on a quiet machine it was the whole story and bounded at 5.1 ms. The join is not merely slow but **unbounded**: a
  grandchild that outlives the killed child keeps the write end of stdout open, so `read_to_end` never reaches EOF —
  a 200 ms budget cost **5.00 s** against a grandchild that slept 5 s, and one that never ends never returns. The
  threads are now left to end on their own, which they do as soon as the dead child's ends of the pipes are closed, and
  the poll no longer sleeps past the deadline: a flat 5 ms step honoured no budget shorter than itself and overshot
  every budget that was not a multiple of it, which is every budget a caller computes from the time it has left.
  Together, with both versions interleaved in the same workers so that neither met a quieter machine, the overshoot of
  a hung child under that load fell from a median of **109.0 ms to 14.2 ms**, p99 977.5 → 565.2 ms, worst seen
  1447.2 → 915.2 ms. **What was deliberately not changed is the spawn**, which still runs before the deadline is taken.
  Charging it to the budget was measured too, and it buys nothing: process creation is the cost, and moving the
  deadline only relabels a slow spawn as a timeout. With the spawn charged, `git` on a 47 ms budget was cut off **565
  times in 1600 instead of 194**, and a child that does nothing at all (`true`) was killed on a 300 ms budget because
  its spawn alone took 344 ms — while the overshoot was no better than leaving it alone (median 11.9 ms against
  14.2 ms, worse at p99 and worst-case). `upkeep::lockfiles` reads a cut-off as the one silence it may not take for an
  answer, so nearly tripling them to recover nothing is the wrong trade. The doc comment is therefore **restated rather
  than made true in full**: the cap is on waiting for the child, and starting, killing and reaping it are outside it,
  and it now says so. The timeout message built with `timeout.as_secs()` reported every sub-second budget as "timed out
  after 0 seconds" — exactly the budgets whose deadline is tightest — and now reads `300ms`, `1.5s`, `60s`; the "timed
  out after" opening is unchanged, because `upkeep::lockfiles`, `leases` and `integrations` each decide a child was cut
  off by looking for it. Three tests, each shown red against the code before the change. The defect stays latent at the
  budgets harness itself uses: on a 3 s budget, 0 of 400 `git` calls were cut off either way. The probe, the runner and
  every raw row are in `experiments/406-run-timed/`.

- **A session's notice about its own background command is no longer filed as a message from the human (#405).**
  `harness done` could not close a task from a background command, because running it created the condition that
  blocked it: the Definition of Done ran `make verify`, which outran the agent tool's foreground limit and was moved to
  the background; the tool then announced its completion, the inbox filed that announcement as `M-n`, and the `inbox`
  acceptance item refuses to pass while any message is untriaged — so the **next** `harness done` was refused, and
  produced `M-n+1` in the act of being refused. The issue went round that loop four times. What made it a loop and not
  a missing case was a premise stated in `strip_system_reminders`'s own doc comment: *"Subagent reports and
  background-task notifications arrive wrapped solely in those tags, and become empty here."* The function matched only
  `<system-reminder>…</system-reminder>` and was a faithful implementation of that sentence; the sentence had stopped
  being true of the wire format. A finished background command arrives as **two sibling blocks** — the preamble inside
  a `<system-reminder>`, the `<task-notification>` *next to* it, not inside it — so the notification outlived the strip
  and `add` filed it, the preamble already gone. A notification *nested* in a reminder was always stripped correctly,
  which is why the obvious patch was the wrong one and why the issue proposed none. The premise is now restated to what
  the data does: each injected block is removed wherever it sits, alone, nested, or beside a human's words.
  The blocking half (`tasks.rs`) is **unchanged and was not the defect**: refusing to close while a human message is
  untriaged is the rule the project wants, and it was correctly enforcing it over a record that should never have
  existed. Filtering notification-shaped text at that one reader would have left the wrong record in `inbox.jsonl` for
  every other reader of it — the session brief's waiting line, the stop gate, `harness inbox list` — which is the shape
  this repository has been bitten by twice: a writer and a reader agreeing on a substring, and the agreement read as
  corroboration. The writer was fixed instead, so every reader is right for the same reason.
  The matcher was widened deliberately and narrowly, with the cases it must **not** reach held by a test that passes
  against the old narrow matcher too: a tag named in prose with no angle bracket, an opening tag never closed, a longer
  tag that merely starts the same way (`<task-notifications-policy>`), another tool's blocks that are the human's own
  material (`<pasted_content>`, an unwrapped `<agent-message>`), and an opening tag closed by the *other* injected
  tag's closing tag. That last one is why each tag is matched against its own closing tag by its own pattern rather
  than by one alternation over all of them: an alternation would have matched `<system-reminder>…</task-notification>`
  and swallowed whatever a human wrote in between — a stripper that eats more being a different defect in the same
  place. Three tests were red against the unfixed stripper and two are invariants green on both sides.
  The escape the issue described — triage, checkpoint and `done` as one foreground command — is no longer needed, which
  matters because it only ever worked while the gate fitted the 600-second foreground ceiling and `make verify` has
  been taking 360–411 seconds: the defect got worse exactly as the test suite grew, and would have become
  "no way to close a task from a session at all" one slow test later.
- **A lesson no longer loses its rule in silence, and two lessons can no longer collapse into a false repeat (#408).**
  `harness lesson add` asks for "what went wrong and the rule that prevents it" and kept the text to 400 characters,
  cutting the **end** — which, in the order its own help names, is the rule. Nothing was said: the command's output on a
  900-character lesson was the line a 40-character one prints. It now reports the cut, says which half a cut takes and
  how to check, so a lesson stored without its remedy is visible at the moment it is written instead of whenever
  somebody next reads the store. The cap itself is unchanged — terse lessons are the point — and this makes no judgement
  about raising it.
  The worse half was quieter. Lessons are deduplicated by a digest, and the digest was taken of the text **as stored**,
  after the cut. Two lessons sharing a long diagnosis and differing only in the rule they end with therefore truncated to
  the same 400 characters and the second was filed as a recurrence of the first — `L-1 came back (seen 2 times)` for two
  lessons that were never the same lesson. A recurrence is the evidence `harness lesson promote` acts on, so the store
  did not merely lose text: it manufactured a repeat that had not happened and then recommended acting on it, and no
  warning line can undo that. The digest is now taken of the lesson **as written**, at both cap sites — `learn`, and the
  `give_lesson` path a lesson arrives on from another engineer. For every lesson at or under the cap this is a no-op,
  because `lesson_digest` already folds case and runs of non-word characters to a single space, so it changes only the
  lessons the cut would have merged.
  Four of the six new tests were shown to fail against the behaviour as it was, in one build, with the new tests and the
  new helper kept and only the three behavioural hunks reverted. They compare the store against **the text the command
  was given**, never against what the store holds, and read `lessons.jsonl` as a file rather than through
  `harness lesson list`: the list echoes the store faithfully, the store already held the cut string, so the two agreed
  for the same reason and a check written across them would have passed on a broken write path forever
  (→ [concepts](docs/concepts.md#memory-and-lessons)).

## [0.2.12] - 2026-12-26

- **New releases reach Orca users again.** Orca's catalog refused 0.2.9 and 0.2.10 because the release tag carried the
  Android app's `gradle-wrapper.jar`, a binary file, and said so only in its own status file. The release tag now
  leaves the Android app on main with the experiment fixtures, and `scripts/orca-release-tree.sh`, which CI runs on
  every pull request, refuses any binary file other than a PNG or JPEG picture.
- **A sign-off binds the content it saw, project items can name a signer, and approvals say who approved (Refs #234).**
  Follow-up to the signer item in #381. A sign-off now keeps the content version it was made on — a digest of the
  item text, the signer it names and a reviewed file's snapshot digest — as well as the commit, so editing the item
  or the reviewed file invalidates the sign-off and re-opens the item even outside a git repository (the commit
  alone said nothing there). `harness task new … --dod "<item>" --signer "<who>"` records the signer on the task's
  acceptance items at creation; a project `[[dod.item]]` takes `signer = "<who>"` (with or without `run`: alone it
  is closed by the sign-off only, and its sign-off lives on the task; `harness dod attest <item id> --evidence "…"`
  in a human's own terminal or registered channel signs it, an agent session is refused). `harness dod list`,
  `harness task show`, the handoff, `harness dod check --json` and `harness board --json` show the signer and the
  sign-off.
  `harness auth list --all` and `harness auth show` print who answered (`answered by <name>` or
  `unverified (未核实)`), standing grants record the approver of the yes that made them (or `by` unverified), and
  `[auth] channel_identity = { name = "Li Si" }` gives a registered chat bridge an identity to record; an unnamed
  channel, and an old record without a `by`, read as unverified and are never guessed. Project items are held to
  their `signer` as to their command: changing it is a weakening that waits for the human. Items without a signer
  and old records behave as before.
- **`harness checkpoint --next "<line>"` writes the next step, not just the log line (#267).** Until now nothing wrote
  under "## Next steps": `harness checkpoint -m` appended to the log, and the one line a successor reads first — what
  do I do now? — could only be put there by hand-editing `HANDOFF.md`. `--next` writes it, **first** under that
  heading, above whatever already stands there, and appends the dated log line as it always did, both under one lock.
  What a person wrote in that section is kept, in its order; the template's own italic line goes, because it is the
  template's and not theirs. `--next ""` is refused rather than ignored — an empty line would satisfy the very check
  that exists to make somebody write one. The session brief already reads that first line as `Next:`, so what you
  write is what the next session is told. Which "## Next steps" a handoff means is now settled in one place
  (`heading_at`): the heading on its own line **below the managed block**, never a mention of those words inside it.
  Using the option on a real task whose own goal named that section found the difference the hard way — the step was
  written into `**Goal** — …`, the real section kept its placeholder, and a reader with the same flaw reported the step
  from the wrong place and so hid that nothing had been written. The reader and the three other writers that place a
  section (`insert_before_log`, `insert_after_heading_block`, `replace_section_placeholder`) go through it too, so a
  task that talks about its own handoff can no longer cut that handoff in half. Strict does not mean brittle: a
  heading line carrying a trailing blank — what a hand-edit leaves, and what many editors strip — is still that
  heading, and it keeps its own bytes when the line is written above it. Without that, the reader reported **no next
  step at all** where a person had written one, and the writer invented a second "## Next steps" beside theirs; both
  are held by tests that fail against the matcher as it was. Every reader goes through it now as well: the section
  excerpt, the log lines and the owner map each find their heading that way, and `harness checkpoint` decides whether a
  handoff *has* a log heading by the same rule instead of by those words appearing anywhere in the file. That reader is
  how several Definition-of-Done items ask whether a section was written, so a task whose own goal or acceptance names
  a section could satisfy the item it asked for out of the block's quotation of itself — `## Scope` in the goal counted
  as a Scope section nobody had written. `replace_section_placeholder`, named in #409 as sharing the arithmetic, now
  keeps a heading line's trailing blanks instead of replacing them with two line endings: the last place a person's own
  line was quietly normalised. Six tests, each shown to fail against the code before the change.
  **This is the prerequisite of A5's target 3, not the target**: putting a
  task down with no next step is still allowed, because switching that refusal on means writing the line into every
  fixture of the golden corpus that pauses or blocks (→ [concepts](docs/concepts.md#handoff),
  [A5](docs/requirements/A5-task-handoff.md)).

- **A worktree dirtied only by content git ignores is given back, and the release says so (#182).** The promise harness
  makes in its own voice — a worktree with uncommitted work is kept — never covered what `.gitignore` names, and nothing
  said so. Measured, not read off the code: a real worktree whose only dirt was a `target/` was removed, and so was one
  whose only dirt was an ignored `secrets.env`, while an untracked file of the same name and contents held its worktree
  back. That line stays where it is **deliberately**. Holding a worktree for ignored content would free nothing on any
  checkout that has ever built — `target/`, `node_modules/`, `.venv/` — and no signal, `--porcelain --ignored` included,
  tells a stale build directory from a hand-written `.env`: both are only "an ignored path is here". So harness follows
  your own `.gitignore` rather than guess which of your ignored files you meant, and stops removing them in silence:
  `worktree removed (2.0 KB, with 1 path git ignores)`. A test pins both sides, so a later reader cannot take the edge
  for an oversight (→ [concepts](docs/concepts.md), [H3](docs/requirements/H3-reclaimed-environments.md)).

- **What you correct in a proposal is no longer lost.** When you say "no, do it this way", `harness inbox triage` names the
  proposal that was waiting for your word and prints the command that keeps your answer. What you changed at one fork on two
  or more tasks comes back there on any work, not only under a like title. `harness growth` shows you all of them, and from
  the third asks whether there is a rule in them to pass on (→ [basics](docs/fundamentals.md#taking-a-call)).

- **`harness gc --auto` run by hand says what it still keeps (#388).** A worktree it could not give back rests for an hour,
  and in that hour the command printed nothing, which read as nothing to do. Now it names the thing, the reason and when it
  tries again. The hooks discard this output, so no session hears more than before
  (→ [concepts](docs/concepts.md)).

- **The testing playbook says that a gate on each branch is not a gate on the merged tree.** Two branches that each pass alone have not tested the tree that merges them, and the case that prompted it is the one nobody checks: both edited one file, git merged it with no conflict, and neither branch's own gate ever held both changes, so a loss there would have reached main green behind honest passing gates.

- **The lanes test says which of its two failures it took, and stops waiting out a patience that is not its own.**
  `two_tasks_are_worked_on_apart_and_each_result_is_told_once` went red on main's only ARM verification
  (`verify and installer (macOS)` on `059cdd9`, job 160310218599) with **an empty panic message**: one
  `assert!(!said.contains("KEPT") && Instant::now() < end, "{said}")` held two unrelated causes under a text that
  described only the first, and the cause that fired was the second. Reproduced on Linux with the same signature —
  a process parked with its working directory in the lane worktree, 5 of 5 runs red after 66 s with a blank
  message — and then read off the lease the failure leaves behind: a hook's own `gc --auto` found the worktree
  occupied a second into the run, printed `KEPT`, wrote `kept: process N works there` on the lease and put the
  lease off for an hour (`reclaim::RETRY`), after which every one of the 550+ `gc --auto` calls the loop made
  printed nothing and reclaimed nothing. **The 60 s budget was never the cause and a larger one could not have
  helped**: nothing under an hour was going to reclaim that lease. The loop now reads the put-off from
  `harness lease list` instead of waiting it out, and — since `--auto`'s patience is not a fault, while what the
  product promises is that the worktree of a closed task goes — asks for it with `harness gc --all` and holds it
  to giving it back. Each of the three ways out names itself and carries the reason the gc gave. 10 of 10 green
  with the occupier present, in 10 s rather than 66. Same family as the upkeep budget above (Refs #371).
- **A handoff that describes earlier code no longer survives putting the work down (#267).** `harness checkpoint`
  now records a digest of the content the note was written on — the digest alone, no file names, beside the record in
  `handoff-content.json`. `harness done`, `harness task pause` and `harness task block` refuse (exit 2, nothing
  changed) while the content has moved on since that note. Git names a tree by its content, so committing exactly what
  the note described is **not** a change and still passes, and a note no digest was recorded for is not called stale.
  Nothing changes while the agent is still working — the Stop hook says it once as a `Note:` and the `handoff` item of
  the Definition of Done is untouched, so a mid-work `harness verify` is not held up — and `harness task export` says
  it and still writes the bundle, because a task is often exported precisely because the agent that knew it is gone.
  Pausing an active task is still the human's call first: that refusal is not spoken over. Shown both ways: against
  `01eeaf0` the same three put-down commands all go through with a note written on code two commits old. **Not in
  this change:** A5's other half, that an open task must state a next step. The reader is there
  (`handoff::next_step_text`, which the session brief now shares) and the refusal was written, but nothing writes that
  line — `harness checkpoint -m` appends to the log, not to "## Next steps" — so it refused a pause nothing could
  satisfy, and turned fifteen recorded cases of the golden corpus red for that reason alone. It needs
  a `--next` option on `harness checkpoint`, or the like, first (→ [concepts](docs/concepts.md#handoff),
  [A5](docs/requirements/A5-task-handoff.md)).
- **A task bundle carries the evidence its handoff names, or says which it could not (#268).** The export read only
  the task record, so an evidence id written in the handoff's prose and nowhere in the record travelled as an id with
  nothing behind it: the receiver read it and could not open it, and no line of either command said so. The export now
  reads the handoff too and carries those records — `meta.json`, and the raw log with `--with-logs` — and an id this
  engineer's store cannot produce is listed in the bundle as not carried, with the reason, said once at the export and
  again at the import. An id the **record** names and the store lacks still refuses the export, because the record is
  the sender's own claim; one only the handoff names does not, because that is usually why a task is being exported.
  Bundles written before the new field still import, and the import reads their handoff itself, so their receiver is
  told too. Shown both ways: against `01eeaf0` the bundle holds only the record's own id (→
  [concepts](docs/concepts.md#handoff), [A6](docs/requirements/A6-workspace-sync.md)).
- **`harness handoff --check` already refused every absolute link target and every link that leaves the workspace
  (#269): verified, not changed.** The check was read against the code and run with the real binary in a scratch
  workspace: `/data/shared/x.txt`, `/etc/hosts`, `/srv/x`, `/usr/bin/python3`, `/workspace/app` and `//server/share`
  are reported in prose, a link target beginning with `/` is refused whatever the root, a link to an existing
  `../outside.md` is refused as resolving outside the workspace, and the routes `/api/orders` and `/v1/users` pass.
  It shipped in 0.2.10 and its five tests still pass unchanged; the issue was open, the behaviour was not missing.
- **A process whose ancestry could not be read is no longer signalled.** `leases::never_signalled` refuses
  pid 1 and every process above this one, and refused as well when the walk up stopped `MAX_DEPTH` processes
  deep with no end in sight — but not when it stopped at a process it could not read at all, which is what an
  ancestor that exits mid-walk, or a `/proc` that will not answer, looks like. Everything above such a gap was
  never seen, so the process asked about may be this command's own ancestor; harness took the unseen tree for
  empty and allowed the signal. It now keeps the lease instead and says which process would not answer, the
  treatment `auth.rs` already gives both incomplete walks. A kept lease is tried again in an hour; a wrong
  signal cannot be taken back. Found by comparing issue #182's acceptance criteria against what #253 delivered
  (Refs #182).
- **A worktree with uncommitted changes is kept because harness says so, not because git happens to.**
  `harness gc` promised to leave such a worktree alone, and it did — but only because `release_worktree`
  shells out to `git worktree remove` without `--force`, so the promise rested on another tool's default,
  which `--force` switches off and a later git could change. Harness now reads `git status --porcelain`
  itself and keeps the lease, saying how many paths are uncommitted; a status it cannot read also keeps it,
  since nothing is given back on no proof. The guard sits beside the one for a commit no branch or tag
  holds, which was already harness's own. Covered by a test that pairs the refusal with the release of the
  very same worktree once the change is committed — neither half alone would catch `--force` creeping back
  in — and by the golden case `leases/release-worktree-dirty`, the first of the 17 `leases/*` cases to
  exercise this (Refs #182).
- **A check that costs nothing is now something the RSI-015 policy can name.** Both gates in front of a pilot
  required a strictly positive token count, so a round whose next useful action was free — replaying a frozen
  corpus, recomputing a shipped report — had no legal shape: `budget_check` refused it as `pilot_invalid`, and
  the scheduling then filed the whole decision under `missing_evidence`, which is a free verification recorded
  as unverified. Two live decisions hit it and both reported it rather than working around it
  (`experiments/rsi-015/cases/rsi-002-round-2/`, `.../rsi-005-three-rounds/`). Both pilot caps at `0` is now the
  registered shape for a check that spends nothing: `zero_spend_pilot`, nothing reserved, no step of the plan run
  under it, and the ledger not read at all, because every gate below that point is a gate on spending. Zero means
  the same on both axes, so `0` tokens with `500` micro-USD is refused — nobody reads a spending allowance out of
  a free check. `plan.reserve_tokens >= 1` is unchanged, and the issue was wrong that it blocked these cases:
  both declare a real reserve (13,000,000 and 14,000,000 tokens) for the round the free check precedes, so
  `pilot.max_tokens >= 1` was the only gate that ever fired. `experiments/rsi-005/loop.py` already reserved
  nothing under a zero cap — nothing fits inside 0 — but filed it as `cap_would_be_exceeded`, which reads as a
  pilot that ran out of room rather than one that never asked for any; it now stops as `zero_spend_pilot`. The
  three records that called this a gap in the policy carry dated amendments, and a test asserts those amendments
  are there, because a pointer that lives in an issue is checked by nothing (Closes #365).
- **An acceptance item can name who signs it off, and an agent cannot sign in their place.**
  `harness dod add "<item>" --signer "<who>"` records the person or role whose word closes it. In an agent
  session `harness dod attest` on such an item is refused with exit 4, naming whom to ask — and so are the two
  ways round it that close the item just as surely, `harness dod waive` and `harness dod rm`, so `harness done`
  cannot close the task without them. It is the same test the product already makes for `harness auth approve`
  and for a sensitive bundle export (`is_agent` plus a registered channel), narrowed to one item rather than a
  new mechanism. The refusal comes before the evidence check, and an open signed item reads "waiting on
  <who> to sign it off": asked for a run first, an agent goes looking for one to cite when what it has to do
  is ask a person. The sign-off keeps who was taken for the signer, the channel, the time and the commit they
  saw; a commit after it re-opens the item, naming both commits, and a commit that cannot be read at all is
  refused rather than read as "unchanged" — the shape `lineage::Stop::Unread` has in `auth::agent_origin`,
  where an ancestry that could not be read is likewise not taken for the human. Identity is read from the channel alone — a
  terminal speaks for this home's engineer, a chat bridge for nobody — and is written as `unverified` rather
  than guessed; an answered authorization request now records the approver the same way (`by` beside `via`).
  An item that names nobody behaves exactly as before, and older records stay byte-identical. What this does
  and does not prove under one system user is written down in
  [Authorization](docs/authorization.md#what-it-does-not-catch): it makes an agent say so instead of doing it
  quietly, and it is not proof that the person signed. Each check was deleted in turn and the test went red for
  each (Refs #234).
- **The brief's upkeep look gets 3s, and a look that ran out of time is no longer the day's look.**
  `an_old_lockfile_is_named_with_its_commit_and_the_ones_nobody_keeps_are_not` fell silent because
  `upkeep::brief_line` ran its look on a 300ms budget covering three git invocations, and under contention
  three of them do not fit. Measured over 2736 looks on a loaded machine: one invocation runs to a median of
  51ms and a 99th percentile of 167ms, the three together to an observed worst of 462ms, and the budget ran out
  on 53 of them (1.9%) — whereupon the look reports nothing due and the brief says nothing about a lockfile
  that `harness upkeep` names in the same instant. Every one of those 54 refusals was the deadline and none was
  a git of any other kind, so the earlier probe that cleared the budget, 60 git invocations with a maximum of
  71ms, was a median-sized margin held against a tail-sized failure. The budget is now 3s: about six times the
  observed worst, a twentieth of `PATIENT`, and a cap rather than a cost, since the three invocations take
  about 20ms on an idle machine. Separately, a look that git was cut off from for want of time no longer counts
  as the day's: `told.looked` is left as it was, so the next session looks again instead of one loaded moment
  buying a day of silence about upkeep that is really due. An A/B at one load, 400 runs each: 13 failures at
  300ms against 0 at 60s; 700 runs on the fixed tree across three load levels, 0 failures (Refs #371).
- **`harness economics score` no longer fails a long task for being nearly due.** `clock_ok` picked its wall-clock
  budget from the time *left* on the task and then compared it with the time *spent* since the task was created —
  two different things. A three-day task entering its last hour was judged against the one-hour blitz budget and
  scored `clock=FAIL` however well it was going, and a task already closed kept picking its mode from the current
  moment, so its score drifted as the clock ran on past it. The budget's mode now comes from the whole span the
  task was planned for, `deadline − started`, which is fixed when the task is created and holds the verdict still
  as the deadline approaches; running past the deadline is its own failure, which the span alone would not catch;
  and everything time-shaped is measured at the task's close, so a closed task's score is settled and reads the
  same a year later. The Score gains `wall.budget_mode`, `wall.overdue` and `wall.clock_basis`, and
  `harness economics diff` leaves `clock_ok` out of the comparison — saying so on its own line — when a baseline
  was saved under the old rule, rather than reading a change of rule as a trend in the task (Closes #271).
- **A block names its ask, and an overdue ask asks for one act (#270).** `harness task block --ask <id>` links the
  block to the sent ask that carries it; the stop gate refuses a block that names no sent ask, so an unrelated sent
  ask no longer releases the stop (a draft, unknown, answered or withdrawn ask is refused by `task block`). An ask
  past its `by` date asks for one act — `harness ask followup <id> --note "…"` (optionally `--by`), `harness ask
  reschedule <id> --by <when>`, `harness ask answer` or `harness ask withdraw` — named once by the next check (the
  stop gate or the brief) and recorded on the ask (`reminded_by`, `reminded_at`) so that date never reminds again.
  A new date is silent until it passes. A task with no ask and no block is untouched.
- **`harness ask send` with no id sends every draft of the task (#270).** It used to answer "no ask in this task"
  while its help promised to send every draft; with an id it is unchanged.
- **`harness ask followup` and `harness ask reschedule`.** Follow up on a sent ask (who was contacted and what they
  said, and a new date with `--by`), or agree a new date on its own; the old date stops reminding and the new one
  reminds once when it passes.
- **A dependency line of a core path cannot close a task without your yes (#266).** With `[core]` declared, a line
  added or removed by a shell or an edit tool holds every stop and `harness done` through a new `core-deps`
  Definition-of-Done item, until an approval, a standing grant or your triaged message covers it. A grant names the
  file and the line (`core-path:<file>#<digest>`), so three yeses to three lines no longer add up to a grant for the
  project. A project-wide grant made by counting before this change is kept on record and not honoured; `harness
  doctor` names it. `harness auth grant owner-decision --scope core-path` (or `--scope core-path:<file>`) still
  writes a wide grant by hand. `harness auth approve`, the chat confirmation, `harness auth list` and `harness auth
  grants` now say what is covered — the line, the recipient, or the shared-change target — instead of "exactly
  this". A repository without `[core]` is asked nothing and sees no new item
  (→ [configuration](docs/configuration.md)).
- **Experiments: export and import a versioned organization acceptance pack (Refs #159).** `experiments/org-x1/` packages approved reusable acceptance assets (acceptance contract, rule, check and regression cases) into a versioned Org Pack bundle that records its id, version, source org, conditions, maintainer and revocation method, with a sha256 digest over the manifest and every item. Raw logs, customer data, credentials, grants/authorizations and old pass verdicts are excluded by default, each listed with a class and a reason; an unapproved asset or one changed after approval never travels, and sensitive content in the payload refuses the export without echoing the value. Import into an empty workspace replays the regression cases through the real binary (`harness prove`); tampered bundles and version conflicts (same version with another digest, a downgrade) are refused without touching the installed tree, a second import is a no-op with the same state digest, and a newer version upgrades in place. An offline experiment only: no product Rust behaviour changed (→ [ORG-X1](experiments/org-x1/README.md)).
- **Read-only team progress summaries across machines, without per-person rankings (Refs #237, SCN-06).** `harness summary export` previews (default, writes nothing) or exports this engineer's open items, deadlines, blockers, pending decisions and evidence ids as `harness.team.summary/v1`; `harness summary merge <files...>` writes one file ordered by overdue risk and waiting-on-decision, marks each source's `generated_at`, and marks sources older than `--stale-after` (default `24h`) not latest. No per-person counts of interceptions, corrections or messages and no message bodies; common sensitive values are redacted; files only, no service or database (→ [team progress summaries](docs/concepts.md#team-progress-summaries-across-machines)).
- **Codex is `enforced`: its gates were seen firing in the real client (#196).** `scripts/codex-gates.py` runs the real Codex
  CLI against a scripted model, without an account, and CI repeats it. **If you use Codex:** nothing is enforced until you
  trust the hooks with `/hooks`; `harness doctor` now warns when you have not (→ [integrations](docs/integrations.md)).
- **What the work used, by task and by tier (Refs #193).** `harness economics usage` gives tokens, cost, time and redone
  runs, main sessions and subagents included, for Claude Code and Codex. What a tool did not report is unknown, and the
  share of flash is given only when 90% is known. `harness retro` has it in one line and names a task whose edits all stayed
  on the flagship. The time of `harness drive` passes now counts in its total. Nothing is routed automatically
  (→ [token efficiency](docs/requirements/A3-token-efficiency.md)).

- **The time mode sets limits, not advice (#195).** One table holds background lanes, the wait for a human and the time for
  further checks; `[time.<mode>]` changes it for a project. A wait that runs out is told once, and `harness auth wait` returns to an
  agent then: undoable route or blocked task, never a yes. A `[[dod.item]]` with `further = true` may be left out for time and is
  listed as `NOT RUN`; everything else runs, even overdue. The human hears when the checks owed need more time than is left
  (→ [the clock](docs/concepts.md#the-clock)).

### Fixed

- **Blocking without `--ask` no longer passes the stop gate.** A block recorded with `--reason` and `--need` alone is
  still accepted by `harness task block`, but the stop gate refuses it until it names a sent ask (`--ask <id>`).
  **If you relied on it:** send the ask (`harness ask add` … `harness ask send`), then record the block again with
  `--ask <id>`; the old `task block --reason --need` still works for the record, only the stop is held.
- **Codex now gets the session brief.** Codex takes hook output that begins with `[` for JSON and drops it without a word,
  and every brief and message line of harness begins with `[harness]`. It never reached the model (#196).
- **A change on another machine is rehearsed, and a broken connection is no result (#197).** A question about a command over `ssh`
  now names the host, shows a recorded rehearsal (or says why there is none) and the way back, before the human is asked.
  Looking asks nothing. When the connection breaks, the result is unknown, and the change does not run again until the host was
  looked at (→ [on another machine](docs/authorization.md#on-another-machine)).
- **The stop gate no longer refuses for ever in dsh (#197).** dsh sends a refusal back as a prompt, which started the count
  again. Both gates fired in a dsh `0.3.0-rc.5` session with a scripted model; the level stays `contract`
  (→ [dsh](docs/integrations.md#dsh--contract)).

- **Change freezes suspend standing grants with a reason and an end time (Refs #238).** A project declares `[[freeze]]` windows in `.harness/project.toml` (`from`, `until`, optional `timezone`, `reason`, `mode = "ask" | "deny"`, `scenarios`, `targets`). Inside a window a matching standing grant is kept but not honoured, and works again the moment the window ends without re-earning it. `ask` asks again naming the reason and end time; an emergency exception is approved with `--note "<why>"`, is single-use and never becomes standing. `deny` refuses outright. Removing or loosening an accepted window is a contract weakening and asks the human (→ [Authorization](docs/authorization.md#change-freezes), [Configuration](docs/configuration.md)).
- **Evidence has limits it states, and can be copied off the machine redacted (#181).** A named artifact over 64 MB, or over 256 MB in one run, is listed in `artifacts_not_kept` with the reason instead of being kept; a record whose `meta.json` cannot be read or whose sealed directory is gone is reported as altered by `harness evidence show` and refused by `harness dod check` and `harness done`. Set `[mirror] target` in `engineer.toml` (a `dir:/path` or a shell command) to copy each finished record redacted: private keys, common API tokens and mainland China phone and resident-ID numbers are replaced, and a `MIRROR.json` binds the sent files to their SHA-256 with the original seal. A failed send never fails the local record; it waits in the queue for `harness evidence mirror --flush`, and `harness evidence mirror --verify` checks a restored local copy. Redaction covers those shapes only, not arbitrary personal data (→ [concepts](docs/concepts.md#evidence)).

## [0.2.11] - 2026-12-26

- **`harness loopx status` works against real LoopX, and 2.4.x is supported.** It ran `loopx todo show`, which no
  LoopX has, so it always failed; it now reads the todo with `loopx todo list --todo-id`, still read-only, and says so
  when the goal has no such todo. `harness loopx version-ok` accepts 2.4.x, after a run on 2.4.0 and 2.4.5. A test holds
  the bridge's arguments to commands LoopX has. The documentation now states a limit: the agent holding the claim can
  replace the todo's validation command and close it, so `harness dod check` is the answer that counts
  (→ [integrations](docs/integrations.md#loopx--bridge)).
- **The testing playbook says how to read a test that only fails sometimes.** Step 6 already said to run
  concurrency tests ten times and treat one failure as a bug; it did not say what the result looks like. A rate is
  a race, but every time — or only under your own launcher — is the measuring harness, and a detached launcher or
  parallel copies writing one fixed path in the checkout cost more to clear than a real race costs to find. Found
  across a day of load sweeps in which three dirty results were the harness and two were the product.
- **A silent upkeep brief now says what it had to go on.**
  `an_old_lockfile_is_named_with_its_commit_and_the_ones_nobody_keeps_are_not` failed 16 times in 100 runs under
  load saying only `a line`, and `upkeep::brief_line` has more than one way to say nothing without saying which:
  the look gives git 300ms and stays silent when that runs out, and a failed state write silences the line too,
  deliberately and without a trace (`line.filter(|_| looked.is_ok())`). The assertion is unchanged — the brief
  must name the lockfile, at that instant, on the first ask — but a failure now prints the state kept for the
  checkout and what the patient `harness upkeep` made of the same moment, which tells a look that found nothing
  from a state that could not be written. The 16 failures are **not** explained: instrumenting every `None` that
  `brief_line` returns, across 100 runs of the original test under the same load, recorded no timed-out look at
  all, and the test then passed 100 of 100 in a fresh container (Refs #371).
- **The taste replay says why its results are overwritten in place and never emptied.**
  `experiments/taste/judge/replay.sh` regenerates into a fixed path that `the_taste_judge_tests_hold` reads from
  another thread of the same test binary. `arena.write_json` keeps each file whole across the rewrite (mkstemp
  and rename) and the step after it holds the content identical between two regenerations, so that reader cannot
  tell which regeneration it got. An `rm -rf` there, for tidiness, would turn a harmless overlap into an
  intermittent failure of `make verify` under load. Comment only.
- **A release no longer waits for an Apple Silicon runner.** v0.2.10 was held up twice because GitHub had none to
  give. The release workflow now builds that archive on the Intel macOS runner and checks its architecture and its
  signature. It is no longer started before it is released: an Intel Mac cannot run it.
- **The prune check now asks what the prune promises.** Yesterday's fix made
  `note_agent_remembers_the_runner_once_and_prunes_the_dead` ask that no entry is left without a numeric `pid`,
  which catches the planted junk entry but is weaker than `note_agent`'s own `retain`: that keeps an entry only
  where the `pid` reads as a number **and** `lineage::alive` is true of it, so an entry with a numeric but dead
  `pid` passed the check. It now mirrors the retain. Shown both ways against a state where such an entry survives
  the prune — the previous check passes there, this one fails.
- **A test said the junk entry went out with the prune, and could not have noticed if it stayed.** The check in
  `note_agent_remembers_the_runner_once_and_prunes_the_dead` read `all(Value::is_object)`, but the junk entry it
  plants is `{"not-an-object": true}` — itself an object, so the assertion passed whether or not the prune dropped
  it. `note_agent` keeps an entry only where `pid` reads as a live number, which is what the entry lacks, so the
  check now asks that: no entry is left without a numeric `pid`. Shown both ways against a state where the junk
  entry survives — the old check passes there, the new one fails with the message it always carried.
- **A passing installer test no longer prints `fatal:`.** `tests/installer.sh` builds a scratch remote and pushes the
  checkout into it; where a run's own git config turns push negotiation on, that probe fails against a remote with no
  refs and git prints ``fatal: expected 'acknowledgments', received 'packfile'`` before falling back and pushing
  anyway. The push always worked; the word beside a passing test is the cost, because the next person reading a real
  installer failure greps for it. The fixture push now sets `-c push.negotiate=false`, which is the form git 2.43
  knows — `--no-use-push-negotiation` is not an option there.

- **A check acts on its environment, and undoes what it did (Refs #316).** A project item takes `claim = [...]`, claimed all or none (two of three devices claimed gives both back), `prepare = { key = value }` and `act = { ... }`, all through its provider. Every operation is authorized at once, without asking at the keyboard, and a yes is spent only when all have one; everything is undone and given back after the run, whether it passed, failed or never started, and what cannot be stays on the task's ledger and holds the task. `harness testbed claim` and `unclaim` take several resources, all or none. Changing `claim`, `prepare` or `act` is a weakening of the contract.

- **Resolve first (Refs #316).** `harness task new` reads what each project check needs of its environment before any work, and drafts an ask for every `needs_human` a provider answers, so a missing account is asked about in the first minute; `harness testbed resolve` reads it again. A provider's `needs_human`, a refusal by the protocol, used to be reported as a failure to read instead of drafting the ask: it now drafts it.

- **Providers registered once for the organization (Refs #316).** `[org] providers` in `engineer.toml` names a directory of manifests, by default `providers/` beside the organization's operations; a repository's or an engineer's manifest of the same name says how the provider runs, but the organization's scenarios hold over it, and `harness testbed list` says which. `on` and `read` take the same path as a spec: `command_on` is gone, and an equality that fails says how the value was read, for both.

- **The k8s lane bridge reaches L3 against a real API server (Refs #316).** `harness testbed conform` ran it through `kubectl` against kube-apiserver and kube-controller-manager v1.38.0 on etcd v3.7.5, with no nodes ([k8s-real.sh](rust/tests/fixtures/testbed/k8s-real.sh) sets it up); a claim on a resource like `device/1` and a task id over 63 characters, both refused by that server, now work, and `prepare` and `compensate` wait for the rollout within the deadline.

- **The compose bridge (Refs #316).** `harness testbed serve compose` is the laptop counterpart of the k8s lane bridge: an instance is a docker compose project, owned by the task in the label `harness.dev/task` on its services. It reads `code.<repo>` from the label `harness.dev/commit` or the image tag, a stopped service as `not running`, and `config.<service>.<VAR>` only by its exact key, each versioned by container id and start time. `prepare` writes an override file and runs `docker compose up -d --no-deps`, with an undo effect any process can compensate; writes and claims (with fencing tokens) take a lock directory under `.harness-compose/`, so of two sessions on the laptop one gets `conflict`. A daemon that does not answer is `unavailable`, a socket the user may not open `needs_human`. Run against a docker snapshot file (`--snapshot`) only: it reaches L3 there; no docker daemon has been reached.

- **A changelog entry's continuation lines are no longer dropped when a branch's entry is replayed onto main's list.** Resolving twelve branches through the same `[Unreleased]` conflict took each branch's own entries by their first line, so the one entry written across several lines (#235's) landed on main as its opening clause alone. The twelve lines are restored; the mistake was a check whose subject was an entry's first line rather than the entry.

- **The testing playbook names the check that fails for the wrong reason.** A test that restates a value it does not own — a default copied from the file it guards, a literal from a config — survives a negative probe and then goes red the day someone changes that value for a good reason, blaming the code. `harness playbook testing` now asks whether a legitimate change to a named value would turn the test red, and names restating a borrowed value as an anti-pattern beside asserting a mock's own output.

### Added

- **Reclaim idle Cargo dependencies on request.** Scan debug registry libraries older than 24 hours, keeping executables and sources. Skip busy or uncertain checkouts.

- **What you expected, held against what came.** `harness bet add` writes down a choice, what lost, what will be seen if it is
  right and when to look. It cannot be edited. On the day the brief says so in one line, and `harness bet settle` puts the
  outcome beside it: that it held takes a run or the human's word. A new bet or task on something like it brings an earlier
  outcome back. No score, and nobody has to bet. `harness playbook judgement` starts with whether to do it at all
  (→ [basics](docs/fundamentals.md#judgement)).
- **The everyday forks of the work have a question, asked from your layer.** `harness judge` asks whether it is worth it,
  what it may cost and who decides; on the way it asks which option, how to test it, and whether to go on. Under each
  question stand the few facts on record, with their source. `harness judge take` keeps the answer beside the task: an
  agent's is a proposal, the human's stands, and where they differ the next work like it is told. `--stop-at` on a budget
  makes the session brief say, once, that it is time to think again. The page lists the situations it knows; `--scene`
  picks one when the title did not find it. No score, and nothing waits for an answer
  (→ [basics](docs/fundamentals.md#judgement)).
- **The ladder goes up to P10, `company` (`4-1`):** a company's direction in technology, over years. Whatever P9 owes, P10
  owes too, `harness growth --gaps` holds a P9's record against it, and the `cio` position now owns up to it. Records and
  `[org.ladder]` tables without the new layer work as before (→ [layers](docs/org-layers.md)).
- **What you leave for later comes back (#191).** `harness task debt` without a text lists what is left here, when it is due
  and where it is in the code. `--when` names a command that makes it due before its date, `--owner` who pays it back.
  Putting it off needs `--why`, from the second time the human's word. It closes when a commit took its marker out, no
  longer when the marker is only gone from the working tree. A new `TODO(T-…)` has to name an open task of yours. The board
  also leaves the follow-up of a waiver that ran out after its task was closed
  (→ [basics](docs/fundamentals.md#something-left-for-later)).

- **A report is judged for the reader you name (#192).** `audience` under `[report]` in `engineer.toml` names the usual one;
  `harness task new --for` or `harness task edit --for` another for one task, a first line `For: quality` for one message.
  The stop check and `harness report lint` use that reader's length, say what they need that is missing, and name the
  reader. `harness report --for lead,quality` starts several versions from one record, and linting them together compares
  their numbers, their open items and the runs they cite. No reader named: the stop check is what it was
  (→ [concepts](docs/concepts.md#reports)).

## [0.2.10] - 2026-12-25

- **A task bundle leaves without raw logs and with a sensitive-content check (#235).** `harness task export` now lists
  every file it would carry with its size first. Raw `output.log` is **not** carried unless `--with-logs` is given: each
  evidence record still carries its command, exit code, commit and the log's SHA-256 and byte count, and an import of a
  bundle without logs writes the record as omitted, not verified (`harness evidence show` says `raw output not
  carried`). Before writing, the export reads the task record, handoff, asks, and every carried evidence
  record (its `meta.json` and its log, decoded base64 runs included) for common sensitive content — a
  mainland China mobile number, an 18-digit resident ID, a PEM private key,
  keys with a known prefix (`AKIA…`, `sk-…`, `sk_live_…`, `ghp_…`, `xox…-…`, `AIza…`, a JWT) and high-entropy tokens
  — and refuses (exit 1) naming the kind, place and a finding id, never the value. A person at their own terminal may
  allow each finding by id with `--allow-sensitive S-…`; the allowance is recorded in the bundle, and an agent session
  cannot make it. Older bundles without the new fields still import and verify (→ [what the check finds and does
  not](docs/cli.md#recipes)). **If you relied on it:** a default export no longer carries `output.log`; pass
  `--with-logs` to carry it as before.

- **A guide to writing a bridge, with a template that reaches L3 (Refs #316).** [docs/bridge-guide.md](docs/bridge-guide.md) takes a company team from mapping its system to the model, through reading faithfully, writing without locks, claims with fencing tokens, undo that any process can do, and the right refusal codes, to shipping the manifest and accepting the bridge in CI. Its template, `examples/testbed-config-centre`, is a config centre bridge in POSIX sh whose system is reached through five functions to replace; a test runs the conformance kit on it.
- **The testbed provider protocol, written down (Refs #316).** [docs/testbed-protocol.md](docs/testbed-protocol.md) is the contract a company writes its own bridges against: transport, manifest, every field, the operations, facts and versions, concurrency without locks, a closed list of error codes, security and versioning. The JSON Schemas are compiled in (`harness testbed schema request|response|manifest`) and a test holds them to the code. Requests now carry `id` and `actor`, refusals a `code`, manifests a `protocol`. Harness refuses a response that breaks the rules, and the conformance kit's L1 now checks that an unknown operation and protocol 2 are refused as `unsupported` and an unknown field is ignored.
- **The k8s lane bridge (Refs #316).** `harness testbed serve k8s-lane` is a provider for lanes that are Kubernetes namespaces (`harness.dev/lane`, `harness.dev/task`): it reads what a request from the task's lane reaches — the lane's Deployment, else the baseline's — with rollouts that are not complete told apart, and writes only through JSON Patches that test `resourceVersion`, so the API server decides between writers on any machines. `bound = "task"` now binds every repository of the workspace the task changed, accepts an abbreviated commit of seven digits or more, and never matches uncommitted changes. A manifest's `command` may carry arguments, and `harness` there is the binary that calls it. Run against a cluster snapshot file (`--cluster`) only; no real cluster has been reached.
- **Verifiable environments, first version (Refs #316).** A project `[[dod.item]]` can carry `[dod.item.env]`: constraints per fact (`equals`, `one_of`, `at_least_version`, `bound = "task"`, `at_least` with freshness, `isolate = "task"`, `claim = true`, `within_s` with `until`), read by `read` commands and by a `provider` — an executable speaking a versioned JSON protocol on stdin and stdout, declared in `.harness/providers/<name>.toml`. Facts are read and checked before the run, which is not started on anything else; nothing is locked: they are read again after the run, and a run during which one moved is void. `one_of` runs once per cell. Windows are observed through the provider, "not yet" told apart from "failed". The spec, fingerprint, validation and windows are sealed in the evidence. `harness testbed` lists providers, identifies instances, runs a conformance kit (L0–L4), and claims, acts and compensates under authorization; a task with an open effect or claim cannot close. Changing `env` or `provider` waits for the human. Tested with local commands and a fake provider; no real lane, config centre, device farm or supplier sandbox has been connected (→ [H8](docs/requirements/H8-verifiable-environments.md)).

- **Deterministic checks are coalesced and their costs learned (#105).** A verification cache key now also covers declared toolchain, file and environment inputs (`[[gates.input]]` in `.harness/project.toml`) and every git submodule's HEAD and working-tree dirt; a changed or unknown input forces a miss, and a project that declares none keeps its exact old keys, receipts and output. Two processes in one checkout running the same check at the same time share one execution — the second joins in flight and reuses the evidence; a failed or killed producer is taken over, never turned into a pass. Checks marked `live = true` (`[[dod.item]]` or `[[gates.part]]`) are never cached or joined and always run. The last 50 completed durations per key give a nearest-rank p95 (fewer than 20 samples is unknown, never zero); each cache hit or joined reuse counts as an avoided execution, shown on the cached line and read with `harness resource costs [--json]`. **If you rely on the old behaviour:** `harness resource costs` is new; a project with `[[gates.input]]`, a submodule or `live = true` sees the new misses and detail suffixes; turning an accepted `live = true` item off asks the human (→ [host resources](docs/host-resources.md#operating-p2-1-coalesce-deterministic-verification-and-learn-command-costs)).

- **Parallel delivery, measured on this repository (Refs #9 #14).** Thirteen deliveries from two rounds of

- **An adoption verdict now says which kind of evidence store held it up (Refs #19 #21).** The gate that came with

- **Scenario rule packs: SaaS, China cloud, customer on-site and hardware (Refs #233).** Four readable TOML packs of ordinary `[[auth.rule]]` entries ship in the binary (`rust/data/packs/`), 26 rules in all, each with a documentation note and at least one ask and one allow sample (`samples.json`): `saas` (Vercel, Wrangler, Supabase, Stripe live, Netlify, Firebase, Fly, Heroku), `cn-cloud` (`aliyun` deletes/stops, `odpscmd` destructive SQL, `ossutil rm/rb`, `lark-cli im`), `on-site` (`scp`/`rsync` of data files to another host, `psql`/`mysql`/`sqlcmd` destructive SQL that is not localhost) and `hardware` (`espefuse.py burn_efuse`, `esptool.py erase_flash`, `fastboot flashing lock|unlock`, `nrfjprog --eraseall`, AWS IoT jobs and registry deletes). Irreversible hardware actions are red lines (`level = "red"` in `data-loss`): always ask, need a plan, take no standing grant, refuse `always`. `harness init` and `harness doctor` recommend a pack from the repository's files and dependencies and enable nothing; the human applies it with `harness auth packs apply <name>` (an agent session is refused, exit 4), and `harness auth packs list|show` read. Offline replay in `experiments/scn-02/` runs 159 samples through the real binary: 47 ask, 55 allow, 57 dev/read-only with 0 false blocks (→ [scenario rule packs](docs/auth-packs.md)).

- **A model for routing heavy work to remote Linux workers (#106).** Offline simulator

- **Experiments: attributing false accepts and false rejects to verifier rule versions (Refs #157).** `experiments/ver-01/` is an offline standard-library experiment with an attribution model: independent verdicts (adapted read-only from `experiments/idv/`), user corrections and production feedback are linked to the original acceptance item, verifier rule version and evidence, deduped by item + version + content digest, and classified as `false_accept`, `false_reject`, `missing_evidence`, `requirement_change` or `unknown`. Only the first two count as verifier errors: missing evidence and requirement changes enter the error-rate denominator but not its numerator, and `unknown`/unattributed stay out of both. Per rule version it reports error rate with explicit numerator and denominator, false-accept/false-reject rates, re-verification agreement, cost and human escalation rate; zero denominators and unrecorded fields are `null` with the unknown IDs listed, never zero. One self-contained reproduction case per kind replays to the same class and rule, and the committed decision basis is kept. A deterministic synthetic stream of 20 fixed seeds covers all four kinds and duplicates: on default seed 1, 25 raw feedback dedupe to 17 (6 verifier errors, 8 non-errors, 3 unknown); the read-only IDV adapter has 0 feedback, so its error rate is `null` and agreement is 12/12. Everything is synthetic, not a measurement of real rule versions. Tests: `experiments/ver-01/tests/test_ver01.py` (68) and `rust/tests/ver_01.rs`; replay: `sh experiments/ver-01/replay.sh`.

- **The RSI-000 record is held to itself (Refs #15).** Two tests read the Day 0 experiment's own directory: every

- **A changelog line merged into a release's notes is caught (Refs #343).** v0.2.9 was dated and a branch open

### Added

- **A round can name the engineer its comparison runs (Refs #22).** RSI-005's compare step always ran the offline
  stand-in, whose runner the plan template named directly along with its 0.05 USD and 60 s caps, so there was no path
  for a real engineer at all. A round's `compare` block can now name `cli`, `model`, `budget_usd` and `timeout_s`,
  each defaulting to what the template held, which it still holds byte for byte so the frozen artefact RSI-015 reads
  is unchanged. Caps that cannot cover a run this repository has already measured — 0.1262944 USD and 313.5 s, from
  the six runs in `experiments/rsi-002/results/report.json` — are refused before the runner is called, instead of
  killing every run and buying no comparison.
- **The read MCP server's tests run in CI, against a pinned MCP SDK, and its capabilities and limits are written down (Refs #273).**
  CI has two new jobs: `mcp` builds the binary, installs `mcp==1.30.0` from
  `integrations/chatgpt/requirements-test.txt` in a throwaway virtual environment and runs
  `integrations/chatgpt/test_mcp.py` with a temporary `HOME` and `HARNESS_HOME`; `codex-plugin` installs
  `@openai/codex@0.177.4` and runs `integrations/chatgpt/test_install.py` in a throwaway home. The supported
  MCP SDK range is `>=1.21.1,<2` (`integrations/chatgpt/mcp_compat.py`); `test_mcp.py` checks it before
  importing the SDK and prints the installed version, the range and the install command on anything else,
  exiting 2. `test_mcp_version.py` and `rust/tests/mcp_compat.rs` cover the range, the message and the pin.
  The enterprise-stack and integrations pages (English and Chinese) now say what the read server exposes
  and what it cannot do; verified versions and manual steps are in `integrations/chatgpt/TESTING.md`.
  (→ [integrations](docs/integrations.md#local-mcp-servers-a4))
- **One catalogue of operations, the organization's included (#184).** `[org] tools` in `engineer.toml` names a file your
  organization ships, and its operations join yours and the project's in `harness tools`. An entry can say how it is
  rehearsed (`harness x --dry-run <name>`) and which operation undoes it; a release without a way back is pointed out.
  Requirements for approval add up, so a repository cannot lift the organization's. **If you relied on it:** an operation
  with a `scenario` now also asks when its command is typed directly, and `harness x` also asks what the command itself is
  known to do, such as publishing (→ [configuration](docs/configuration.md#projecttoml)).
- **Nine more replay seeds, and a measured answer about what a hidden acceptance may assert (#16).** The replay-seed
  catalog is 20 seeds in 19 problem groups: ten more candidates were screened from this repository's merged history
  and nine became seeds, the tenth screened out because the state its check needs — an accepted project contract — is
  the human's to give. Each acceptance is classified in its reference as measuring behaviour (an exit code, a file's
  bytes, the ids or shape of what was written) or its environment (a sentence, a budget, a path); eight measure
  behaviour, one also measures the machine. The claim that environment-measuring acceptances break more was tested
  against wording-only twins of five seeds and did not hold at this distance from `main`
  (→ [`rsi/README.md`](rsi/README.md#round-3-2026-12-25-nine-more-seeds-and-what-an-acceptance-may-measure)).
- **A worker record says which workspace a deliverable came from, and carries the seal of the evidence it
  names (Refs #29).** Two states that used to be one, each: a deliverable records `workspace`
  (`<machine>:<mark>`, the mark being the repository's own first commit, or `unmarked` when nothing tells
  that tree apart), and every evidence id records `evidence_seal` beside `evidence_store` — what that store
  had sealed over the kept run, written only when harness read the record there and the store's chain
  vouched for it. `harness worker check` now reports three workspace states per deliverable — here,
  elsewhere, or a path of that name holding **another tree** (a problem) — and reads the file from disk only
  where its workspace is, so a workspace left on the other machine is no longer called a missing file. Proof
  read where that store cannot be reached says it was verified when it was recorded; proof carried here is
  held to its seal, and a copy that is not the record the seal covered is refused rather than believed. A
  seal is the store's own — it says the record is unchanged since it was sealed, not that what it recorded
  was true — and `worker check` prints that with the states. Exit codes are unchanged; `--json` gains
  `workspace[]` and `proof[].seal` (→ [worker record](docs/worker-record.md)).
- **What happened, and what is proven to have caused it (#188).** `harness timeline` puts commits, recorded runs, events
  and the deploy, configuration or log files you import on one clock, each with its source. A stretch nobody recorded
  says `no data`, and a file whose times name no zone is refused. `harness hypothesis` keeps the possible causes: only
  two runs, one with the cause and one without, confirm one. `harness report lint` and the Definition of Done refuse a
  root cause that cites anything else. **On an incident:** a `## Root cause` in the handoff must now cite a confirmed
  hypothesis or say `Unknown:`; `[dod] disable = ["cause"]` turns it off (→ [concepts](docs/concepts.md#what-happened-and-why)).
- **A new release on one machine first.** With `[update] after = "@ada"` a machine installs a release only once ada's
  human vouches for it. `harness self trial` holds a release against the one before by the tasks closed with each,
  `harness self vouch` lets the others have it, and taking it back tells them
  (→ [updates](docs/updates.md#one-machine-first)).
- **A skill reaches other machines, and is installed on a human's yes.** `harness skill share pdf --to @bob` offers a skill of
  your agent tools. Over there `harness skill show` prints all of it and says which files are programs and what it asks
  for; `harness skill accept` installs exactly that, and a change waits for a new yes
  (→ [concepts](docs/concepts.md#on-another-machine)).
- **A high-risk change is not done on unit tests alone (#189).** Give your checks a test `level` and `[risk.high]` the
  lowest one: a new query with only unit tests stays open, and the item says that `integration` is missing. Skipping it
  takes your waiver, with a reason. `harness init` drafts the levels it finds in your scripts as comments and names the
  missing ones. Projects that name no level are checked as before (→ [concepts](docs/concepts.md#project)).
- **Whether your dates hold, for you alone.** `harness estimate` compares the first date you gave each finished task with
  when it closed: a median and the middle half, the tasks furthest off with what is on record about them, and whether a
  slip was put on record before the date passed. With fewer than 5 it shows no typical value. A new date gets one line
  when your last plans clearly ran over; it changes nothing. `harness playbook estimating` is the method
  (→ [engineering basics](docs/fundamentals.md#dates-that-hold)).
- **What is due although nobody asked.** `harness upkeep` lists lockfiles no commit has touched for 90 days, checks that
  passed and failed on the same commit, and what the project declares under `[[upkeep]]`: a rehearsal with a period and a
  command, or a date such as a certificate's. Each line has its fact and the command that would make it a task; nothing is run or
  filed, and only a passing run ends a rehearsal's turn. The brief says it in one line, at most once a month for the same thing.
  Changing or removing a declared item asks the human (→ [upkeep](docs/fundamentals.md#upkeep)).
- **Taking on a system nobody can explain any more.** `harness takeover [path]` puts on one page how a system or directory is
  run and verified and when that last passed, where to start reading, what is on record about it, and who can be asked.
  What it could not find it names, one question each, with a line that makes a task of them. It writes nothing.
  `harness playbook takeover` is the method (→ [engineering basics](docs/fundamentals.md#taking-on-a-system)).
- **Somebody else's change on one page.** `harness review <branch>` shows what a reviewer starts from: the files that cost more
  than a revert when wrong, tests changed or lost, files repaired again and again, what the author claims, what harness
  could not see, and the questions these facts raise. It reads git, runs nothing and gives no verdict. With `-t <task>` it
  adds the task's record and how to sign; who may sign has not changed. `harness playbook review` says how to read a change
  or a design and how to write a finding (→ [basics](docs/fundamentals.md#reading-somebody-elses-change)).
- **Readable code and claims of speed are checked with what you already have (#190).** `harness init` and `harness doctor`
  name a linter that nothing runs, and `harness bootstrap --linters` drafts its check. A change under `[risk.high]` is read
  by another session. A task that promises something faster owes `measured`: the same benchmark before and after, or
  `## Measurements` in the handoff. **If this is too much:** `[dod] disable = ["measured"]`
  (→ [basics](docs/fundamentals.md#a-claim-of-speed)).
- **`harness comments scan --changed` reads only the comments a task added.** The scanner compares a whole comment with the
  code below, and `harness comments apply` no longer cuts a comment in half or deletes lines inside strings. About one
  finding in eight is still wrong, so it is off as a check until you put it in.

### Fixed

- Text written by somebody else, such as a commit subject in `harness timeline`, could carry escape codes to your terminal.
  They are taken out wherever harness prints it on one line.
- `harness growth --days` with a very large number no longer crashes.
- A finished lane could keep its worktree for another hour, or refuse `harness lane drop`, because its own process was still
  standing in it.

### Fixed

- **`harness handoff --check` refuses every absolute link target and every link that leaves the workspace (#269).** A
  Markdown link target that starts with `/` is refused whatever the root is, and a relative target is resolved from
  the task root through `../` and symlinks before it is accepted, so `/data/shared/x.txt` and a link to
  `../outside.md` no longer pass. Plain text refuses a longer list of roots — `/data`, `/srv`, `/etc`, `/usr`, `/workspace` and
  network shares — while a route such as `/api/orders` still passes (→ [concepts](docs/concepts.md#handoff),
  [A7](docs/requirements/A7-portable-references.md)).

## [0.2.9] - 2026-12-25

### Added

- **A requirement page for verifiable environments in OTA and IM (Refs #316).** H8 lists what makes those two kinds of product hard to verify (a supplier oracle, live data, an irreversible order, ten services in a lane, multi-party devices, old clients, external push, scale) and answers each with a dimension of the environment, a bridged system and a proof that the run reached its target. It proposes providers as executables speaking a versioned JSON protocol, isolation per task and optimistic validation instead of locks (developers on other machines never see a local lock), and the fingerprint sealed on the record. Only the page; nothing of the target is built (→ [H8](docs/requirements/H8-verifiable-environments.md)).
- **Seven more replay seeds, and a holdout problem of its own (Refs #16 #21).** `rsi/` holds 11 seeds in 10 problem
  groups: ten candidate fixes from this repository's own merged history were screened and seven became seeds
  (`integrate-symlink-tracked`, `doctor-broken-cli-not-wired`, `brief-closing-line-room`, `zcode-process-hook-argv`,
  `hooks-unadopted-directory-quiet`, `triage-task-needs-its-task` in exploration, `doctor-disabled-hooks-not-wired`
  held out), each verified base-fails / fix-passes through `harness rsi seeds --verify`. The three screened out carry
  their reason in `rsi/gaps.json`. The holdout split now holds a problem of its own, not only a variant of an
  exploration seed, so a verifier's rotation can swap the hidden seed; a holdout **variant** still needs an
  exploration seed for its problem. `harness rsi seeds --report` states the sample size in problems and how many
  held-out problems are independent of exploration (→ [replay seeds](rsi/README.md)).
- **An Android app, as a preview built from source.** `apps/android` shows on your phone what the desktop app shows, and
  approves once or denies. It talks straight to the desktop app, with no server and no account: scan a code to pair.
  Buttons are off until you run `harness auth channel phone`, and an approval asks for the phone's screen lock. Run in
  an emulator only, not on a phone (→ [Android app](docs/android.md)).
- **A Claude Code or Codex session settles its own usage into a round (Refs #17).** Start it with `HARNESS_ROUND=<round>`
  and `HARNESS_ROUND_POOL=<rsi|seller|org>`: each turn is reserved at the prompt — refused when the round cannot hold
  it — and each model call is settled with its model and tokens, read from the transcript Claude Code writes, or from
  Codex's `PostModelRequest` hook as each request ends (a seventh hook, wired by `harness integrate codex`). A task
  agent's calls go to the round of the session that spawned it, marked with the agent that made them: counted once,
  never twice with its parent's. Usage that cannot be read is settled as unknown, never zero; the same usage seen
  twice is charged once. Tested against fixtures in the shape each tool records, not a live session
  (→ [metering an agent session](docs/economics.md#metering-an-agent-session-into-a-round)).
- **A run names what it was made on, and an item can require it (Refs #236).** `harness prove --on-read
  hw='<command>'` keeps the first line the command prints just before the run, with the command; `--on env=staging`
  keeps a value as declared, checked by nobody. A value that cannot be read stops the run. `harness dod add "…" --on
  hw=B` makes an item that only a passing run about `hw=B` attests: a pass on hardware A is refused, naming what it ran
  on. A project `[[dod.item]]` can carry `on = { hw = "B" }` with `read = { hw = "<command>" }`: the values are read
  before its `run`, and on anything else it is not started. Runs and items that name nothing are unchanged on disk.
- **Experiments: adaptive admission re-measured after the P1-2 merge (Refs #138).** `experiments/host-138/` re-runs direct, fixed and adaptive on the current build with the 4-agent, 2-package, 12-round balanced benchmark and a single-worker control: Mac (14 CPUs, Node 26; adaptive 0.394 s vs fixed 0.471 s, direct 0.233 s, 9/12 wins), and two quiet 4-CPU Linux VPS hosts (Node 22; adaptive 0.707/0.922 s vs fixed 1.155/1.669 s and direct 2.799/3.771 s, 12/12 wins each), with launch, admission, Node CPU, peak RSS and identical output sha256 recorded. An explicit `HARNESS_RESOURCE_SLOTS`/`HARNESS_RESOURCE_JOBS` ceiling caps the adaptive plan, and pressure stacks on top of it; a new integration test holds both.
- **See what ran without a question (#183).** Off by default. With `[audit]` in `.harness/project.toml`, every call the
  authorization gate lets through leaves one line: which program, for which task and why. No arguments and no output,
  since they can hold secrets. `harness auth audit` reads it by reason, so you see which programs no rule knows. An agent
  can switch it on; switching it off takes your word (→ [what ran without a question](docs/authorization.md#what-ran-without-a-question)).
- **Approve or deny in the desktop app.** Run `harness auth channel desktop` once in your own terminal, then press
  **Approve once** or **Deny**: no more copying a sentence. A red line still needs its target typed, an answer
  counts only for the request as it was shown, and an app that an agent started is refused. Off by default
  (→ [allow the buttons](docs/desktop.md#allow-the-buttons)).
- **Credentials by name (#198).** You register a credential once, with the place you already keep it: the system keychain,
  an environment variable, or a tool such as 1Password. `harness secret run --use <name> -- <command>` hands the value to
  that one command after your yes, and takes it out of the output, encoded forms included. The project sets how long and
  how wide a yes holds; your words change it while the work goes on, and an agent can only take less. Production
  credentials ask every time (→ [credentials by name](docs/authorization.md#credentials-by-name)).
- **Who has done such work before.** `harness engineer record --area payments --layer P7` lists what each engineer on this
  machine closed in that area, at that layer or above, from the closed tasks themselves. It rates nobody and assigns
  nothing. Closed tasks now also record their layer, areas, harness version and how much the engineer knew
  (→ [closure record](docs/record.md#who-has-done-such-work-before)).
- **A release is noticed.** A change that gives a package a new version owes how it goes out, how it is taken back and who
  looks afterwards, at every layer. **If your project releases often:**
  `[dod] disable = ["rollout"]` switches one of the three off.
- **harness no longer proposes a layer.** 0.2.8 read one from the files a change touches. A layer is how somebody thinks
  about the work, so whoever does it states it (→ [engineering basics](docs/fundamentals.md#a-layer-is-an-angle-not-a-size)).
- **What you did, for you alone.** `harness growth` drafts what you did over half a year: every line names its source, and a
  result nobody recorded stays blank. `--gaps` says which kinds of experience of a layer are not on record, without a
  score.
- **An agent's push to `main` has to carry a verified commit.** Where the project states `[gates] verify`, the hook now
  refuses a push to a protected branch when the commit was not verified as it stands, the contract was weakened, or the
  command does not name the commit. `harness verify --publishable` checks and prints the command to run. An approval no
  longer gets an unverified push through (→ [a push to a protected branch](docs/authorization.md#a-push-to-a-protected-branch)).
  **If you relied on it:** switch the check off, and the question with it, with
  `disable = ["shared-change.protected-push"]`.
- **Pass on what one engineer knows.** `harness lesson share L-3 --to bob --run E-…` gives another engineer on this machine what one of
  them learned, with the run that shows it works, once the human says so. `harness lesson shared` tells whether the
  mistake came back there, and `harness lesson withdraw` takes it back. `harness memory share`,
  `shared` and `withdraw` do the same for memories, and say when a copy is out of date. `harness playbook add` keeps a
  playbook of your own beside those that ship, and `harness playbook share` passes it on and counts how often it is opened
  (→ [concepts](docs/concepts.md#passing-on-what-you-know)).
- **Boundaries are declared with help and cannot be dropped quietly (#186).** `harness bootstrap --boundaries` drafts who
  owns what from your CODEOWNERS file, and a check for the architecture tool you already use. A project check with
  `path`, `bad` and `good` is a rule that proves itself: it has to fail on the bad sample and pass on the good one before
  it counts. **If you use `[[owners.area]]`:** every cell of the owner map must now be filled, and removing or changing an
  area asks you first (→ [configuration](docs/configuration.md)).
- **A change on a request path shows its call chain (#187).** Code changed under a `[core]` path needs a hop table in the
  handoff. The Definition of Done names the hop with an empty cell, the calls that do not fit in the time limit, and the
  layers that retry on top of each other; a hop that no run shows is marked inferred. `harness chain` draws the table as
  a graph, and `harness chain --from <file.py>:<function>` drafts it from Python code. **If your project declares
  `[core]`:** this applies from the next task; `[dod] disable = ["chain"]` turns it off
  (→ [configuration](docs/configuration.md)).
- **What one engineer knows reaches other machines.** `harness exchange join <repository>` joins a private git repository
  you share; then `--to @bob` passes a lesson, memory or playbook on to bob's machine, and `harness exchange sync` on
  each side hands over, updates, takes back and reports what came of it (→ [concepts](docs/concepts.md#on-another-machine)).

### Changed

- **A worker record says where its evidence lives, so a move does not read as a loss (#29, ORG-02).** Each evidence id in
  the record now carries the evidence store it was found in (`evidence_store`: the machine's own name, the engineer home's
  name and a digest of the store's path), written only when harness looked in that store itself. `harness worker check`
  reports one of three states for every deliverable and every execution — **proved here** (the evidence resolves in this
  machine's store), **proved elsewhere** (the record names a store this machine cannot read, and says which), **not
  proved** (nothing at all, or recorded in this store and gone) — and prints all of them, so nothing reads as proved by
  saying nothing. Continuing a worker on a second machine keeps the owner, budget, deliverables, open items and evidence
  pointers; a store this machine cannot read is never called missing and never called proof. What a store id cannot
  prove: a machine says its own name, so it points at where to look, nothing more
  (→ [continuing on another machine](docs/worker-record.md#continuing-on-another-machine)).
- **Another organization's peer mail stays out (#29, ORG-02).** A worker no longer sends an ask to, reads, replies to or
  is briefed with the peer mail of a worker in another organization: `harness ask send --channel engineer` to one is
  refused (exit 4, the ask stays a draft), mail another organization left in the mailbox is not listed, `harness brief`
  says only how many were withheld, and `harness ask reply` to it is refused (exit 4). Engineers without a worker record
  have no organization, and their mail reads as before (→ [worker record](docs/worker-record.md#three-guarantees)).
- **`harness worker use` finds the session itself (#29).** When `HARNESS_SESSION` is empty, as in a command an agent runs
  itself, the step records the session the agent's session-start hook noted for the agent process above the command.
  When there is none, the step is recorded without a session and says so; it is never guessed
  (→ [worker record](docs/worker-record.md#commands)).
- **One delivery, booked in both places (#29).** `harness worker deliver` marks its delivery key effective in the
  worker's round, which `harness economics reconcile` counts, and refuses when that round does not exist. A key is marked
  once, whichever of `worker deliver` and `harness economics round --effective` came first
  (→ [economics](docs/economics.md#round-budgets-reserve-settle-reconcile-a3-accounting)).

### Fixed

- **The benchmark case no longer names internal identifiers.** An interface number, a schema pair, a hotel count, the exact dates, an internal package path in a test, a vendor name in the identifier rule's word list and a real interface number in its tests and the expression playbook are replaced with neutral ones. The rule behaves the same. The repository's history still holds the old text.
- **`harness worker show` reads back the open items it prints (#29).** A task in no layer made the text view exit 1 with
  ``missing field `layer` ``: the view is serialized and read again to print it, and the fields that are left out
  when empty (`layer`, `blocked`) had no default. `--json` was unaffected.
- **`harness rsi reverify` no longer hangs on a commit dated after the clock (#32).** It fed `tar` the base and
  candidate trees from the thread that also read `tar`'s errors. GNU tar warns once per file when the archive's
  dates are in the future, and a few thousand warnings filled the pipe: both processes waited for ever. The feed now
  runs on its own thread. Found by RSI-012 round 2, whose scratch commits are dated ahead of the machine clock.
- **Looking at your lanes no longer costs a lane a second agent run.** `harness lane list`, and the front
  session's hooks that report lanes, ran `git status` in each lane's worktree, and git then briefly locks that
  worktree's index to update it. A worker whose `git add` or `git commit` met that lock failed. Its pass was
  lost, and the lane ran the agent once more on the same task: a second paid run. harness no longer takes that
  lock for any git command it only reads with. Agents' own commits in your checkout can no longer fail on it either.
- **A lane that ends while you are looking at it is no longer reported as interrupted.** `harness lane list`, and
  the front session's hooks that report lanes, read a lane's record and then looked for its process. A lane writes
  down how it ended just before its process goes, so one that ended between the two read as `interrupted — its
  process is gone`, and what it had recorded — `not done` with what the Definition of Done still lacked, or `done` —
  was thrown away. The record is now read once more before that one answer stands; every other answer comes from the
  record alone, as before. A lane whose process really left without a word is still `interrupted`.
- **A blind seed bundle no longer hands out an answer as a diff (#16).** `harness rsi seeds --blind` bundled a task
  whose starting commit is another bundled task's fix, so diffing the two starting trees gave that fix away. It now
  holds such a task back, names it on the command line (the bundle itself carries only the count) and leak-checks the
  bundle's manifest too. The ZCode replay seed's hidden acceptance had been edited to follow main and failed on its
  own fix; it checks the wiring again, and `--verify` is 4 of 4.
- **`harness rsi sample` takes a relative directory.** `harness rsi sample ./dir` failed at `git init`.
- **The session brief keeps its closing line again (#15).** The brief grew (the priority ladder, the approval
  in the authorization line, the task's priority and time used) until a full task filled the 2000-character
  budget and its last line, ``Method: … Done is `harness done`, never a sentence.``, was the first to go, as before
  RSI-000's fix. That line now keeps its room: an optional line above it is left out first. The default
  `[brief] max_chars` is 2400, so a full task's handoff, ladder and closing line fit. **If you relied on it:** set
  `[brief] max_chars = 2000` in `engineer.toml`.
- **Your approvals are protected under every path an agent may write.** With `HARNESS_HOME` set, a command could write
  `$HARNESS_HOME/engineers/<name>/auth.json` and so approve itself. A program that named `~/.harness/…/secret-leases.json`
  could allow itself a credential. Both are refused now.
- **A handoff section added below the template's empty one is read.** It used to count as empty.
- **`harness prove -- npm publish` asks like `npm publish` does.** A command behind `harness prove`, `harness queue run` or
  `harness resource run` was not looked at, so a red line could be crossed unasked.

## [0.2.8] - 2026-12-24

### Added

- **harness keeps itself on the latest release (#200).** Using it is enough: in the background, at most once an
  hour, a release is downloaded, checksum-verified, tried and swapped in, and nothing waits for it. The next session
  says in a few lines what changed. `harness self changes` has it all, `harness self rollback` goes back, and
  `[update] auto = false` stops it. A harness up to 0.2.7 needs the installer once more
  (→ [updates](docs/updates.md)). **If you relied on it:** harness made no network request of its own; an
  installed release now asks GitHub for the latest one.
- **Credentials, permissions and shared environments are asked about.** Two new scenarios. `access` is a red
  line: cloud roles and secrets, a repository's secrets, members and branch protection, a production cluster's
  secrets and roles. `shared-change` covers writes to a production cluster or host, `terraform apply` and its
  kind, deploy scripts pointed at production, image pushes, merging a pull request and pushing straight to a
  protected branch. Three approvals make it automatic for that target, whatever the pull request number or image tag.
  Pushing to another owner's repository is now a `publish` red line, and dropping a column or an `UPDATE`
  without a filter on a remote database is `data-loss`. **If this is too much:** switch off one rule with
  `disable = ["shared-change.image-push"]`.
- **`[environments]` names what is production.** harness reads names only (`--context`, namespace, host, the current
  kubeconfig context). Add the ones that do not say `prod`, and exempt the ones that do but are not. A command
  whose cluster cannot be told runs, and `harness retro` counts it.
- **See which scripts hide a command that asks.** harness reads what `make <target>`, `npm run <script>` and shell
  scripts of the project would run. It does not ask yet: `harness doctor` names the entry points that hold such a
  command, `harness retro` counts the ones that ran, and you decide which get a rule.
- **A changed evidence record no longer counts as a pass (#181).** The log, metadata and artifacts of each run are
  digested, and the digests chained. When a file differs, `harness evidence show` names it and exits 2,
  `harness dod check` and `harness done` run the check again, and an attestation or claim that cites the run is
  refused. Older records are shown as not verified and keep working. An artifact that could not be kept is listed
  with the reason instead of vanishing. Whoever can write the store can still rebuild the whole chain: quote a
  seal elsewhere to show that (→ [architecture](docs/architecture.md#evidence-is-sealed-in-a-chain)).
- **What a session leaves running is given back by itself (#182).** Hooks register the background processes,
  containers and worktrees a Claude Code session starts, for the task in hand, and the end of the session gives them
  back. After a crash the next hook does. Only what can be proven to be the session's is taken: daemons that may
  serve others are listed as unknown, and a worktree with work in it stays. **If you relied on it:** a server started
  with `nohup … &` now ends with its session (`harness lease add process <pid> --ttl 3d` keeps it), and a lease you
  registered for a process, container or worktree is given back when its time is up, without `harness gc`.
  `[resources] auto_reclaim = false` turns this off (→ [leases](docs/concepts.md#leases-and-reclamation)).
- **A warning when the machine runs short (#182).** Once, when a disk is 90% full or the load reaches 2 per core,
  with the task whose registered things hold the most. `[resources]` has the thresholds.
- **Work follows a LayerFS Branch, not the path it is mounted at.** In a LayerFS Workspace mounted on this
  computer, approvals and the accepted contract cover the whole LayerFS project, and the task in hand stays with
  its Branch when the Branch is mounted somewhere else. A Workspace harness cannot identify waits for your
  approval of its contract. Run on Linux with LayerFS 2.0.0; macOS is not tested
  (→ [LayerFS](docs/integrations.md#layerfs--workspace-identity)).
- **Verify a LayerFS Commit, on this computer or in a Sandbox.** `harness verify --workspace <sandbox>:<name>` runs
  the project's gate in that Workspace and records the Commit, root, contract digest and environment. A pass is
  reused only for the same tree, files git ignores included. Nothing is installed in the Sandbox
  (→ [Verify a Commit](docs/integrations.md#verify-a-commit-on-this-computer-or-in-a-sandbox)). In a Workspace
  mounted on this computer, plain `harness verify` now also runs again when an ignored file changed.
- **Every requirement of the design brief has its own page.** Each of the 36 states its design, what enforces it and
  where, what is left and how it is evaluated ([design brief](docs/design-brief.md)). The brief was read against the
  code again: 10 requirements are built, 23 partial, 3 only advice. A test holds rows, pages and named code together.
- **Design, review and tests follow what a change touches.** A change to data structure, a contract, infrastructure,
  money or access, or your own `[core]` paths needs somebody else to have read it, on every layer, and each finding is
  an item. Data structure and contracts also need a recorded decision. A migration needs more than a unit test. A new
  `TODO` names its owner: `harness task debt` makes one with a date. Wording and everyday code owe none of this.
  **If this is too much:** `[dod] disable = ["reviewed"]`, or `tested`, `debt`.
- **From release to look back.** `harness task rollout` shows what ships and what is not ready. `harness retro -t` puts
  one task on a page: planned and actual time, changes, rework, repairs since, improvements. A fix is tied to the
  earlier task that changed the same code. `harness task improve` leaves an improvement with an owner and a date.
  P7 and up write down how a change goes out (`rollout`). **If you have an incident open:** the task that owns its
  cause now needs a deadline.
- **Verification as deep as the change is risky (#185).** `[risk.low]` in `.harness/project.toml` names paths whose
  changes run their own light check instead of the gate; `[risk.high]` names the ones that owe extra checks on top
  of it. Only the human waives those, on the record. An agent cannot widen `low` or narrow `high` without asking.
  `harness task depth` moves one task off that baseline when the human says so. Without either table nothing changes (→ [concepts](docs/concepts.md#project)).
- **Priorities say why, and the human's order holds (#185).** `--why-urgent`, `--why-important` and `--harm now|possible` on
  `harness task new` and `harness task edit`; the board names what has no reason. `harness task order` records the
  order the human stated, which only harm under way overrides. When a message or a deadline moves a task up, the next
  prompt says so. **If you relied on it:** between equal tasks the one the human spoke about last now comes first,
  instead of the oldest.
- **`harness retro` shows the share of time spent on checks (#185).** It counts turns from now on, in tools whose hooks
  report the end of one.
- **A desktop app, as a preview built from source.** `apps/desktop` shows what waits for you, what an agent calls
  done with an item still open, the evidence behind each item, and where the next agent starts. It reads the CLI's JSON,
  has no way to approve, and comes with an example recorded from a real run. Run on Linux only; macOS is untested
  (→ [desktop app](docs/desktop.md)). `harness handoff --json` is new for it: the handoff as last written, writing
  nothing.
- **A LayerFS Branch is published only when verified.** An agent's `layerfs branch publish` is refused when the
  Commit has no passing verification, its contract was weakened or main moved, and no approval gets past that. It
  has to name the Commit and the main it was verified against, and asks you until three approvals.
  `harness verify --workspace <sandbox>:<name> --publishable` is the same check for scripts, and prints the command.
  Deleting a LayerFS Store or project and publishing with `--force` ask every time, and commands inside
  `layerfs workspace exec` are read by the usual rules. LayerFS does not enforce any of it
  (→ [Check before a publish](docs/integrations.md#check-before-a-publish)).
- **Finding where a claim can be checked (Refs #189).** `harness bootstrap --environments` lists, without running
  anything, the test levels a repository's Makefile targets and package scripts name, browser-test configurations,
  Testcontainers, CI pipelines, compose services and fixture directories, and says which of unit, integration, API and
  end to end nothing names. The new `verifiable-environment` playbook is the method: from the claim to the level where it
  fails, find before building, prove the check reached its target and could fail, and ask early when that level is
  someone else's.
- **Several tasks in the background for one front session (#194).** `harness lane start <task> <task>` gives each task a
  worktree, a branch and a headless agent. How many work at once goes by the time mode and machine pressure; the rest
  queue and say why, and the human changes the number in a sentence (`harness lane limit`). The next prompt tells each result once, and a task counts as done only when its checks pass on the
  final tree. A lane that died is shown as interrupted and `harness lane resume` goes on. Inside Orca, Orca makes the worktree and shows the
  lane. Tested with scripts in place of the agent and of Orca (→ [lanes](docs/concepts.md#lanes-several-tasks-in-the-background)).
- **Seven positions, splitting work, and a proposed layer.** `harness engineer as` (or `harness setup --as`) says what you
  work as: which items are asked earlier and who reports are written for. A part says what it carries
  (`harness task fork --carries`), and `harness task plan` shows what nobody carries, what is at risk and who has to
  answer. `harness dod check` proposes a layer when a change outgrows one task. P9 writes down what the work is worth.
  **If an agent lowered layers for you:** it now needs your message, `harness task edit --layer … --from M-n`.
- **Experiments: verification across a handoff, and batched reminders (Refs #128, #156).** `experiments/idv/handoff.py`
  refuses altered packages and judges only what the receiving end observes again. Both ends are Python processes on one
  machine; a handoff between two real agent tools is still unverified. `experiments/att-02` compares per-item reminders
  with decision windows on synthetic streams: half the interruptions on the primary stream, but 10 of 10,000 further
  synthetic days gain an omitted or overdue item, so per-item stays the default. Human minutes are modelled, not
  measured.

### Changed

- **A reverification verdict now has to be backed by runs the verifier kept (Refs #19 #21).** The adoption gate
  used to trust two strings in a file: anyone who could write `<dir>/reverify/report.json` could name themselves
  the verifier and write `accept`. `harness rsi reverify` now declares the candidate binding on every recorded
  point run (`rsi.candidate`, `rsi.base_sha`, `rsi.candidate_sha`, `rsi.diff_sha256`, `rsi.fold`, `rsi.arm`,
  `rsi.point`) and carries the fold's inventory in `coverage.points`. `harness rsi adopt` reads the verdict back
  against those records in the **verifier's own** engineer home — found through the machine's roster, never through
  a path the report names — and refuses unless every point the spec names was measured on both arms of every
  repeat by an intact record the verifier made about this candidate, whose exit code matches the outcome the
  report prints and whose outcomes add up to the gain it claims. A hand-written accept, a report with invented
  evidence ids, a half-measured fold and a report lifted from another candidate are each refused by name. This is
  a bar, not a trust anchor: whoever can write the verifier's home can still record whatever they like there, and
  reverification and adoption now have to run on one machine. **If you relied on it:** reports written by hand no
  longer pass; produce them with `harness rsi reverify`, and give the verifier an engineer of their own on the
  machine (`harness engineer add <name>`)
  (→ [what holds the report up](docs/rsi-adapter.md#what-holds-the-report-up)).
- **An RSI source candidate reaches an owner decision only behind an independent verifier (Refs #21 #19).**
  `harness rsi adopt <dir>` used to file the owner-decision ask for a source candidate on its own validation alone.
  It now refuses unless a reverification report accepts exactly that candidate: same `base_sha`, `candidate_sha` and
  diff hash, produced by a verifier other than the candidate's author (`parties.author` / `parties.verifier` in the
  report), with `verdict.decision` `accept`. The refusal names the report it read — missing, stale, about another
  candidate, or rejecting — and quotes a reject's reasons and evidence ids. `harness rsi reverify` now also
  demonstrates the rollback on every run and records it in the report: a demonstration that does not restore the
  base tree is a reject reason the verifier reads. **If you relied on it:** pass the verifier's report with
  `harness rsi adopt <dir> --reverify <report.json>`, or leave it at `<dir>/reverify/report.json`; v0 candidates
  (`playbook:` / `tool:` / `check:` / `config:`) are unchanged
  (→ [the adoption gate](docs/rsi-adapter.md#the-adoption-gate-rsi-011--rsi-004)).
- **An agent's word alone no longer closes an acceptance item.** `harness dod attest` used to take any text, so "looks good
  to me" was enough. The evidence now names a run that passed since the task began (`E-…`) or the human's own message
  (`M-…`), and their words are quoted on the record. **If you relied on it:** a URL, a file or a commit alone is refused, and so is a
  `dod review` by the session that did the work;
  record a run with `harness prove -- <command>`, or attest from your own terminal, where any words will do. Items attested
  before stay attested.
- **A change cannot be verified by checks it loosened itself.** The contract only remembered the command, `make verify`;
  the script behind it could be emptied unseen. A task now gets a `checks` item when what the gate runs changed, or when
  the change has fewer tests or assertions or more skipped ones. A separate agent session or the human looks, and
  `harness dod attest checks --review <digest>` records it. **If you relied on it:** `[dod] disable = ["checks"]` turns
  the item off (→ [concepts](docs/concepts.md)).
- **A new worktree no longer gets around the accepted contract.** Its first contract used to be trusted whatever it
  said, so weakening `verify` in a fresh worktree passed without a question. It is now compared with what you
  accepted in the repository's other checkouts: the same or stricter is taken at once, looser asks you.
  **If you relied on it:** a worktree whose `.harness/project.toml` demands less than its siblings' needs one approval.
- **Long command lines are checked faster.** What each built-in tripwire can begin with is worked out once, not for
  every command on the line. 14,000 chained commands: 2.4 s to 0.35 s in a debug build.
- **A red line is explained before you are asked, and approved by naming its target.** The agent first files
  `harness auth plan <id> --impact … --rollback …` (or `--no-rollback "<why>"`). The notification keeps what
  harness read itself, such as the commits a force-push drops, apart from what the agent says. You answer
  `approve <id> <target>`; a wrong or missing target approves nothing, on a Codex card and in its dialog too.
  The yes is for one use within thirty minutes, and lapses when the commits to be pushed change.
  **If you relied on it:** a script or chat bridge that answers red lines with `harness auth approve <id>` has
  to pass the target as well.

### Fixed

- **A repository can no longer drop its own operation's approval unasked.** The accepted contract did not cover
  `[tools.<name>]`, so deleting the `scenario` line from `project.toml` was enough for `harness x` to run the
  operation without a question. Dropping or changing an approval, or removing the operation, is now a weakening of
  the contract: you are asked, and the accepted approval stays in force until you agree. **If you relied on it:**
  accept such an edit with `harness init --accept`.
- **A repository can no longer lift an approval you asked for.** When `engineer.toml` and a repository's
  `project.toml` both declared an operation of the same name, the repository's entry replaced yours whole, `scenario`
  included, so `harness x` could run without asking what you had marked as needing your yes. The repository's `run`
  still wins; the approvals of both files now add up. **If you relied on it:** remove the `scenario` from your own
  `engineer.toml`.
- **Process 1 is never signalled (#182).** Run as root, `harness gc` and `harness lease release` sent it a stop
  signal when a lease named it. It is refused under every identity now, as is any process that runs the command
  itself. Stopping a leased process also stops what it started.
- **A killed `harness verify` no longer keeps its gate slot (Refs #103).** The gate inherited the read end of its own
  output pipe, so once harness was killed it could block on a full pipe and hold the slot forever. Its writes
  now fail instead of blocking, so it can finish and free the slot. A gate that is still running keeps it.
- **A Codex decision card needs a real choice (Refs #108).** The inline form has a required field, and an accept
  without it decides nothing: a client set to ask nobody can send one by itself. A Codex shell is also recognised by
  `CODEX_THREAD_ID`, and the gate reads human-only commands passed as an argument list. **If you installed the
  relay:** run `sh integrations/codex/install.sh` again.
- **Connector tools are asked about like the command line (#232).** Merging a pull or merge request through a
  connector now asks as `gh pr merge` does, and is remembered per repository. So do messages sent with Feishu/Lark's
  `im_v1_message_create`, Twilio's `CreateMessage`, Resend, Postmark and Brevo, and sending a saved draft. For Feishu
  three approvals count for that recipient. **If this is too much:** `disable = ["shared-change.pull-request-merge"]`
  switches merges off, on the command line too.

- **Connector calls are weighed by what they are given (#250).** Pushing a file to `main` through GitHub's or GitLab's
  connector, `kubectl` and Helm tools with a production context, and `DROP TABLE` sent to Supabase or Neon now ask as
  the same command does, with the same red lines and grants. Your own branch, other clusters and reads still run
  (→ [connector tools](docs/authorization.md#connector-tools)). **If this is too much:** list a sandbox project or
  connector under `[environments] local`.

- **Engineering basics are asked for by layer, out of the box.** A rollback plan from P6 up or when a change touches
  migrations or infrastructure; a recorded decision and a look after release from P7; the teams affected from P8; who
  moves and what retires at P9. `harness task watch` leaves the look after release as a task of its own.
  (→ [engineering basics](docs/fundamentals.md)). **If this is too much:** `[dod] disable`, item by item.
- **From question to sign-off.** `harness ask add … --default` records a question somebody else decides and what is done
  meanwhile; the report then says who decided it, or that it was assumed. `harness task card` shows the requirement on
  one page. From P6 up a task says who it is for and what it leaves out. A task that fixes a defect shows one command
  failing, then passing.
- **Changed: `harness dod attest` reads what it is given.** A message that says the item is untested no longer signs it
  off. From P6 up a run is cited with `--quote`, the words that show the item. When a later message changes the
  requirement, what was attested before it opens again.
- **Incidents.** `harness incident` opens one and asks the human to declare it. While it is declared, for at most four
  hours, steps approved beforehand with `harness auth grant --incident` run without asking. Red lines still ask.
- **Production by hand now asks.** Changing rows, structure or sessions of a production database, and printing a
  production pod's environment or a secret, used to run. **If this is too much:** `disable =
  ["shared-change.sql-production"]`.
- **Changed: a standing grant for `kubectl rollout` or `helm rollback` covers one action on one workload.** Grants made
  before named only the namespace, so these ask again.
- Fixed: a removed acceptance item's number is no longer given to the next one, and `harness report` shows what an
  attested item rests on.

## [0.2.7] - 2026-12-23

### Added

- **Pick up where the last agent stopped in Orca.** Choose **Resume work** to see the last check and evidence ID, handoff and next step for the current task. Setup focuses the new terminal when possible and keeps retries from starting overlapping installs. The release tag leaves experiment data on main so the complete CLI fits the community catalog.

- **Verify only what a change can break.** Name the parts of the gate and the files each reads (`[[gates.part]]`).
  `harness verify` and `harness done` then run again only the parts whose files changed since they passed. A changed
  file no part reads runs the whole gate; so does `harness verify --whole`. Adding or changing a part asks the human.

- Opt into CPU and memory aware admission with `harness resource run --adaptive -- pnpm run build`. Compare direct, fixed and adaptive runs with the [frontend benchmark](docs/host-resources.md) (#138).
- **Pressure-, priority- and parent-aware scheduling (Refs #103).** `harness resource run` now schedules heavy foreground commands by machine pressure with hysteresis, an interactive reserve, a priority queue that ages waiting jobs, and a per-parent slot budget. `harness resource status` adds `pressure` (level `ok|elevated|critical`, source, `available`, `changed_at`, `changes`, raw signals; Linux PSI `/proc/pressure/*` plus cgroup v2 limits, macOS `memory_pressure` free percentage plus swap/swapout deltas, or `HARNESS_RESOURCE_PRESSURE_FILE` JSON override for tests; missing data reads as `ok` and never blocks), `waiters` (priority, base/effective priority, waited ms/s, parent), `interactive_slots`, `parent_slots`, `aging_per_sec` and `heavy_limit`; existing keys are unchanged. `harness resource run` gains `--priority interactive|normal|low` (default `normal`), `--interactive` and `--parent <id>`; interactive jobs use the extra interactive reserve slots (`HARNESS_RESOURCE_INTERACTIVE_SLOTS`, default 1) and are ordered before heavy waiters without counting against the heavy ceiling, heavy admission is lowered under `elevated`/`critical` pressure (`slots`, `slots-1`, 0; never kills a running job) and returns after a bounded hold, waiters age by `HARNESS_RESOURCE_AGING_PER_SEC`, dead waiters are dropped, and descendants share a parent budget (`HARNESS_RESOURCE_PARENT_SLOTS`, default 2) without deadlocking. Default `harness resource run -- <cmd>` behaviour and nested-call rejection are unchanged. `experiments/host-103/` replays five contention traces (burst, pressure spike, starvation, parent fan-out, dead waiter): interactive p95 10 ms vs 950 ms FIFO baseline, pressure changes bounded to 2, low-priority job admitted in 2600 ms vs 4000 ms unaged; wired into `make verify` by `rust/tests/host_103.rs`. Docs (EN + zh-CN): host-resources, cli; `rust/command-line.txt` regenerated.

- **The research loop's timing policy keeps its own rules (#90, from #207).** A mapping can no longer grant what the timing
  decision still requires. The parent round's suggestion is chosen first among the eligible candidates. A small
  experiment counts as answered only when its comparison is conclusive. It may repeat an inconclusive one within
  `max_attempts` (default 1) and the same caps, which now count cached tokens and unknown usage, and its task is
  closed when it stops. Tested offline; no model was called.

- **Independent delivery verification pilot, V01–V05 (Refs #123–#127).** `experiments/idv/` adds a verifier side (`verifier/`: frozen contract record with amend-by-version, 12 synthetic holdout cases and answer key, simulated read-only probe, two-round offline blind runner, Chinese delivery summary and recorded results) and keeps the executor side (`pilot.py`: manifest-bound pins, three-state verdicts, invalidation propagation and `recheck_only` keeping `first_failure`). `rust/tests/idv_pilot.rs` runs the public regression, the verifier tests and the blind run in `make verify`. Offline synthetic pilot: signer, probe and clock are simulated, not a real acceptance sign-off.

### Changed

- **Red lines ask every time.** `money`, `data-loss`, `exposure` and `publish` never become standing: not after three
  approvals, not with `always`, not with `harness auth grant`, and one click in the tool's own prompt is not
  enough. **If you relied on it:** `disable`, `decision = "allow"` and `mode = "allow"` no longer switch these
  off; take one exact target off the line with `[[reclassify]]`, and it still asks. Older grants on a red line
  are kept but not honoured; `harness doctor` names them. Your own rules can be red too: `level = "red"`.
- **A force-push or delete of several protected branches names them all.** Only the first was shown.
- **Public claims match the current wiring.** The capability matrix no longer says OpenCode or GitHub Copilot Stop is unwired: both stay `experimental` and use the borrowed adapter when agent-hooks or agentseam is on PATH. Grok Build and CodeBuddy write hooks from their published contracts. The integrations landscape intro matches that table. `harness doctor` still warns when Claude Code `disableAllHooks` is true, and no longer also reports Claude Code as wired in or OK. README and the command reference mention that doctor reports this key. Integration levels are unchanged.
- **ECO-01 current-state notes.** The 2026-12-22 measured ECO-01 pages keep every measured cell, including ZCode marked `enforced` as that day's record. A dated note on the ECO-01 README, both capability matrices, and the design brief now says current code and docs call ZCode `documented`, because no live ZCode session was re-run and earlier removal left `hooks.enabled` true; that `harness doctor` reports Claude Code `disableAllHooks` when it can read that setting; that current code and docs call Grok Build, Antigravity, and CodeBuddy `experimental`, while those ECO-01 rows remain the 2026-12-22 measurement; that current code wires Grok Build and CodeBuddy as `experimental` from their published contracts; that Antigravity's native `hooks.json` is unwired and the borrowed adapter is used when agent-hooks is on PATH, staying `experimental`; and that OpenCode and GitHub Copilot are `experimental`, their Stop is not simply wired, current code installs the shared skill, and the borrowed adapter is used only when agent-hooks or agentseam is on PATH. Older ECO-01 sentences that said doctor did not check `disableAllHooks`, and the 2026-12-22 plan to keep ZCode `enforced`, are marked as that day's finding or plan. The nineteen tools are not equally supported. The design brief's tool counts match `integrations.rs`: twenty-five tools, one enforced, two documented, six experimental, ten contract, three coexist, two bridge, one channel. No tool was raised to `enforced`. No live model session was run.

### Fixed

- **ZCode uninstall restores `hooks.enabled`.** Removing harness took its hooks out and left `hooks.enabled` true
  when other hooks remained, so the file still claimed hooks were on. Uninstall now puts the switch back to the
  pre-install value. ZCode stays `documented`; no live ZCode session was re-run.

## [0.2.6] - 2026-12-23

- Show the task title, check or requested action before its ID in human-readable output. Use the JSON views of task, evidence and approval lists for automation. Short replies and report tables now flag unexplained IDs beyond numeric APIs.

### Changed

- **The stop gate judges every stop of a turn.** On Claude Code it refused once and let the next stop through,
  because `stop_hook_active` was set. Now the limits alone end a turn: three refusals without progress, ten
  against the same items, or twelve in one turn (new: `[stop] max_blocks_per_turn`). The task then stalls and you
  are notified. Progress is another open item, a changed tree or new evidence; a bare `ls` no longer counts.
  An unreviewed output counts against the same limits. A turn may pause once for each running subagent or check.
- **The hooks answer faster.** The built-in tripwire patterns are compiled when a command first needs them,
  and one that cannot match how the command begins is not compiled. Release build on a 4-core Linux machine:
  before a tool call 83 ms to 40 ms, on a message 80 ms to 23 ms. Your own rules are still compiled, and
  mistakes in them reported, when the policy is read. A pattern that cannot be compiled counts as tripped.
- **`make verify` uses every core.** `scripts/rust-test.sh` deals the unit tests out to several processes, runs
  the other test programs beside them, and fails if a listed unit test did not run. Dependencies are optimized
  in debug builds. The same tests took 132 s instead of about 1,130 s on that machine. `HARNESS_TEST_JOBS`
  limits it; under `harness resource run` it keeps to the budget it was given.

## [0.2.5] - 2026-12-23

### Added

- [Codex approval cards](docs/authorization.md) bind one-time host decisions to a repository and its requesting checkout, with explicit receipt readback (#108). The host pinned to any checkout of a repository presents requests filed in any of its linked worktrees (the card names the requesting checkout); a request from another repository is refused. `sh integrations/codex/install.sh` installs or refreshes the bundle and the `harness_approval` MCP entry in one command.
- **A panel in Claude Code.** With the plugin, `/harness-board` shows what waits for you and what the task in hand
  still lacks; one line above the prompt says it in short. It can draft an approval; only you can send it. Run in
  a real terminal client; the desktop, VS Code and mobile apps are unverified.

- **JSON for a panel or an app.** `harness board --json` is one snapshot of open and closed tasks, their last
  verdicts, waiting requests and asks. `auth list`, `auth show`, `ask list`, `evidence list` and `evidence show`
  take `--json` too. They run no check and write nothing. Each verdict says whether the tree has changed since.
- **Review linked outputs automatically.** In an adopted project, supported local files under Downloads and office documents in the checkout trigger a file-bound review at Stop or in a completion summary. Structured writes in Downloads can open it earlier. A different identified session must attest. Ordinary answers and source links need no new steps.

- Require expected outputs at task creation. Missing writes and unchanged files keep the task open.

- Track remote delivery links per task and require matching readback for selected providers. Stop catches missing entries even on retry.

- **Project rules first (#163).** Review possible shared requirements before triage or recall storage.
  New feedback needs `--scope personal|task|project`. The task checks committed `--rule` references.
  In adopted projects, feedback memories require a personal source via `--from`. Old triage stays valid.

- Rule references now recognize named Python tests in `test_*.py` and `*_test.py` alongside the code.

- The agent instructions now ask for a regression test when a shared rule can be checked automatically. Verify that a violation fails.

### Changed

- **`harness doctor` does not call a tool wired in when its CLI cannot start.** A directory on disk can still be found, and the warning that the CLI cannot start stays. Doctor no longer also reports that tool as wired in or OK, including when hooks are already in place. Integration levels are unchanged.

- **README first act.** The opening demo now tells the payment-retry story as the first working seat of the company loop: the goal, a machine-checked definition of done, commit-bound evidence, a human decision on an irreversible action, and a handoff the next session can open. Install stays after the roadmap.

### Fixed

- **`harness done` finishes when a command it feeds does not read.** A task recall, notify or archive command that
  ended without reading its input could end harness too, with no message: the task was closed and the steps after
  it did not run.

- **A same-length edit made in the second git's index was written is seen.** The tree identity that keys cached
  verdicts could miss it, so an old pass could be reused.

## [0.2.4] - 2026-12-23

### Added

- Write the name first and keep useful IDs beside it. Final replies can now flag bare numeric API IDs even in short answers. Run the installer again to update managed instructions.
- **Review a finished file.** `harness dod review D1 --file result.pdf` opens a manual acceptance item for independent review. Optional `--against` and `--extract` show word changes. The review expires if any input changes.
- **Honest integration gaps for Issue 11, without raising any tool to enforced.** README and integrations pages now match `integrations.rs`. ZCode is `documented`: hooks are installed from the recorded contract, no live ZCode session was re-run here, and earlier removal left `hooks.enabled` true. The capability matrix no longer says Gemini CLI is unwired after ECO-02; the level stays `experimental`. `harness doctor` reports Claude Code `disableAllHooks: true` when it can read that setting, and reports a tool whose directory is here but whose CLI cannot start. Grok Build and CodeBuddy CLI get experimental hooks from their published contracts. Antigravity's native dialect is still unwired; agent-hooks can install its adapter when that binary is on PATH. No live model session was run for this change.

## [0.2.3] - 2026-12-23

### Added

- **Per-place gate slots (Closes #9).** A place admits two heavy gates at once by default, so `harness verify` stays parallel across checkouts. The project's verification gate takes a slot when it runs; `make verify` enters the same queue through `harness queue run -- make verify`. `harness queue status` shows holders and waiters, with pid and process group. A dead holder whose gate group is gone is reclaimed; a waiter that stops heartbeating past the TTL is dropped. `HARNESS_PLACE_SLOTS` sets the count. Handoff refreshes and checkpoints take the same advisory lock as the other shared writes. Journal appends stay unlocked after a concurrent append test kept every line intact.

### Fixed

- **RSI-016 result files stay complete JSON under `make verify`.** `experiments/rsi-016/policy.py` writes result files by renaming a sibling temp file into place, so a reader never sees the truncated destination that `Path.write_text` leaves while rewriting. `rust/tests/rsi_016.rs` also runs the Python suite and `replay.sh` one after the other, because the replay rewrites the same committed `results/` files the suite reads.

## [0.2.2] - 2026-12-23

### Added

- **Frontend submodule bootstrap experiment (P1-1, #102).** `experiments/host-102/` adds an offline, re-runnable experiment for path-selective frontend submodule initialization, gitlink checks, pinned frozen offline installs, a shared pnpm content store with checkout-local writable trees, a reuse key covering submodule content including dirty inputs, lockfile, workspace manifests, patches, Node ABI, package manager, OS/arch/libc, build flags and relevant environment (missing inputs are a miss; secrets never enter keys or logs), serialized per-key population, atomic publish and producer-failure tolerance, plus a backend-only path. `sh experiments/host-102/replay.sh` runs the 24 tests and both benchmark arms; `rust/tests/host_102.rs` wires it into `make verify`. No Rust product code or CLI changed.
- **SELL-08 customer trial window in the RSI schedule (`experiments/sell-08/`, issue #89).** Offline
  rehearsal on synthetic data only (no publishing, customer contact, telemetry or money): one
  replayable request per need carries problem evidence, the observation window start/end with its
  timezone, prep and re-verify minutes, what a missed window costs, the smallest reversible
  alternative and the owner; first qualified delivery, reuse and payment are separate blocks, and an
  unknown amount is `unknown`, never 0. The same need appears in two samples that differ only in the
  window: with room and a verifiable upstream change (`4c53dae`, private golden seat roots) the full
  build is deferred; with the window moved before the next review it is re-evaluated now and the
  reversible small trial is scheduled (or handed to the owner when no room is left) while the heavy
  feature keeps waiting. Counterexamples: a failed restatement test changes the explanation first; no
  demand evidence stops expansion; only a reproducible blocker on real delivery goes to Builder; an
  interaction count never becomes revenue. The same opportunity is one queue entry (`Q-aefc97d3`,
  `source_kind = trial-window`, shaped like an `evolve queue` Entry, unknown estimates, null score);
  closing a window saves missed / on_time / unknown, checks the expected waiting loss with the same
  trial action next round and records the schedule before and after (missed changes the next
  schedule to `hand_to_owner`). `samples/timing.json` replays through `harness evolve queue
  --timing`. Tests: `experiments/sell-08/test_sell08.py` (20), `rust/tests/sell08.rs` (3); no Rust
  product command changed.
- **SELL-02 second-company deployment cost model (`experiments/sell-02/`, issue #33).** An offline,
  synthetic-only trial of what a second company pays to deploy and when it pays back. Four cost
  categories (one-time setup, ongoing management, model spend, customer-specific assets; 37 items
  with 7 unknowns left `null`, never 0), every measured number bound to its upstream file in
  `inputs/sources.json` (344 facts re-read by `validate`). Equal-quality comparison of manual vs
  reuse under the two opposite approval rules from RSI-012: for A Helioscope Press both are 0/8
  missed reviews and 0/5 false blocks, reuse checks in 49.35 ms vs 196.91 ms (-74.94%) and needs 0
  owner minutes to adopt (manual 1.0 est.); for B Bramble Hollow reuse is a no-op (copying A's check
  false-blocks 7/7). The second company's Org Pack draft cost more on the successful call ($3.0385 vs $2.3274) but less including failed attempts ($6.0721 vs $6.7172): no consistent evidence the second deployment is cheaper. The
  payback grid over 5/20/100 qualified deliveries has 5 pay-back scenarios (0.17-1.75 deliveries at
  low setup, 0.32-3.26 at high setup) and 3 that never pay back (single lane, or low rate against a capped model failure). Take-away
  asset inventory (11 assets; the 10 items a task bundle does not carry checked against
  `harness::bundle::NOT_CARRIED`), stop-service list, 12-row pilot acceptance table and 12
  assumptions that still need a real customer. Tests: `experiments/sell-02/test_sell02.py` (23) and
  `rust/tests/sell02.rs` (3); replay `sh experiments/sell-02/replay_sell02.sh`. No Rust product code
  changed; market validation stays TODO.
- **Lease environment and frontend cache/service reuse (P1-3, #104).** `harness lease add` gains an
  optional `--env <name>` (`dev`, `staging`, `prod`, ...), stored on the lease record (omitted when empty,
  so existing `leases.json` records and outputs stay byte-identical) and shown by `harness lease list` as
  `[dev]`. A lease now names its task, its checkout (`root`) and its environment, so the same port or
  browser-profile name in two environments is two things, never one. `harness gc` and lease release are
  unchanged in behaviour: an active consumer (a live process, an unexpired lease, an open task) keeps its
  lease; a crashed owner's lease is due at once and its recorded cleanup runs. The offline experiment
  `experiments/host-104/` proves the cache and service rules: an input-addressed immutable build cache
  (all inputs in the key; a changed or missing input is a miss; a read-only cache is reused across
  checkouts while writable outputs stay checkout-local), lease-backed ports, browser profiles, watchers and
  dev servers per task/checkout/environment, and reclaim that leaves no unclaimed listener — with measured
  warm-vs-cold build times and idle-process counts separated from simulated ones. Tests:
  `experiments/host-104/tests/test_host104.py` and `rust/tests/host_104.rs`.
- [Host resources](docs/host-resources.md). Inspect foreground jobs, limit concurrent heavy commands across checkouts and reclaim idle managed scratch on macOS and Linux.

## [0.2.1] - 2026-12-23

### Added

- **[Orca plugin](orca/README.md).** Install the full CLI, set up detected agents and initialize or resume a workspace from the sidebar. The CLI and plugin share one release tag.
- **Time-bounded, compensated waiver (Item 37, slice 3 — owner approved 2026-12-22).** `harness dod waive`
  gains optional `--until <when>` (the same durations, clock times and ISO dates `--due` takes; a past moment
  is refused), `--compensate "<control>"` and `--because <class>` (validated against the project's `[priority]
  ladder`; an unknown class is refused listing the allowed ones). `Item` stores `waived_until`,
  `waive_compensate` and `waive_because` with serde defaults and skip-when-empty, so old `task.json` records
  and plain `dod waive --why` stay byte-identical. An expired waiver re-opens itself: `evaluate` returns the
  item as a failing verdict whose detail says `waiver expired <when>` with the compensating control and the
  original why, so `harness dod check` exits non-zero, `harness done` cannot close and the stop gate refuses.
  The first time an expiry is seen (in `dod check`, `done` or the stop gate) one queued follow-up task
  `Re-check waiver <item> on <task>` (acceptance: the waived item is fixed or the waiver renewed) is created
  without taking focus, its id is kept on the item (`waive_followup`) and `dod.waive_expired` is journalled;
  calling again creates nothing. `harness task show`, `harness dod list`, the session brief, the handoff and
  the closure line show `waived until <when> (because <class>; compensate: <control>)` or `waiver expired
  <when>`; `harness record` counts waived items by class. Docs (EN + zh-CN): concepts, authorization and cli;
  `rust/command-line.txt` regenerated.
- **Block evidence above `hygiene` (Item 37, slice 2 — owner approved 2026-12-22).** `harness task block` gains
  `--tried "<path already tried inside your authority>"` (repeatable) and `--why-human "<why none of the tried
  paths can resolve it — what only the human can give>"`. A task whose `severity` is above the ladder's lowest
  class (`incident`, `exposure`, `gate`; a custom ladder's classes above its last) is refused without at least
  one non-empty `--tried` entry or without `--why-human`, naming the missing flag; a task with no severity or at
  the lowest class blocks with `--reason`/`--need` exactly as before, and `--reason`/`--need` and
  `[gates].require_block_recommendation` keep their checks. `Blocked` stores `tried` and `why_human` with serde
  defaults and skip-when-empty, so old `task.json` records and blocks without them stay byte-identical. The stop
  gate refuses a blocked above-hygiene task whose blocker lacks either, with a message naming the flags and the
  class (counted in the existing stall limits like other reasons), and lets it through once both are recorded and
  an ask is sent; the blocked-task hint names `--tried`/`--why-human` for tasks above `hygiene`. `harness task
  show`, the session brief (default and trimmed), the handoff managed block and `harness board` show the tried
  paths and why-human, unchanged when empty. Docs (EN + zh-CN): concepts, authorization and cli now say what is
  enforced; `rust/command-line.txt` regenerated. Slice 3 (`dod waive --until/--compensate`) follows.
- **Priority ladder and task `severity` (Item 37, slice 1 — owner approved 2026-12-22).**
  `.harness/project.toml` gains an optional `[priority] ladder`: precedence classes highest first, default
  `incident > exposure > gate > hygiene`. `harness task new` and `harness task edit` take `--severity
  <class> [--severity-evidence "<fact>"]`: a class above the ladder's lowest (`hygiene` by default) is refused
  without a non-empty fact, a class not on the ladder is refused listing the allowed ones, `--severity none`
  clears both. `severity` / `severity_evidence` are stored on the task record (omitted when empty, so old
  records stay byte-identical), shown in `task show`, the session brief (which also prints the ladder and the
  gate-conflict rule), the handoff and the closure line (`harness record` counts closed tasks by severity),
  and `harness board` sorts by class first: an `incident` P1 before a `hygiene` P0; a board where no task has
  a severity is unchanged. `harness doctor` prints the ladder in force. Docs (EN + zh-CN): the ladder and the
  gate-conflict default (a lower gate that exists to prevent the higher-class harm is not a conflict — find a
  path that satisfies both; otherwise take the higher class and record an exception). Slice 2 (`task block
  --tried/--why-human`, `dod waive --until/--compensate` enforcement) follows.
- **Shared-adapter rehearsal on two tools (#91, ECO-02).** `experiments/eco-02/` tries one borrowed-adapter path (one `~/.agent-hooks/hooks.json` entry, one shared skill, one project contract) on two tools with native hooks — Gemini CLI 0.74.1 and OpenCode 2.6.5 — on one handed-over task: worker 1 wires Gemini CLI and does D1; worker 2 reuses the same wiring with OpenCode, imports the task bundle, does D2 and closes the task. The real adapter is not on PATH here, so a labeled stand-in (`stub/`) is used; levels stay `experimental`. The replay checks the handoff, the preserved foreign hooks, the single harness `Stop`, the rollback, the failure examples, one relevant and one unrelated upgrade, a deferral record with a `harness evolve queue --timing` replay, and a cost table whose independent baseline and human minutes are unknown (never 0). Decision: keep the in-house adapter glue (`adapter_wire` + `normalize_borrowed_payload`) until a live run with the real adapter passes; drop the idea of a native in-kernel dialect. `sh experiments/eco-02/replay_eco02.sh`; `rust/tests/eco_02.rs` runs the 107 offline checks and 11 tests in `make verify`.
- **Research timing (#86).** `harness evolve queue --timing FILE` explains when to start, try a small experiment, wait or stop. The original ranking and budget stay intact.
- **Escalation gate (P5–P9).** `harness task escalate --layer <above> --why "<the root cause>"`
  records that a task's root cause lives above its layer. The task then gains an `escalation`
  Definition-of-Done item and cannot close until it is raised to that layer (`harness task edit
  --layer`) or an ask carrying the escalation is sent to that layer's owner (`harness ask send`);
  `[dod] disable = ["escalation"]` switches the item off. Shown in `task show`, the brief and the
  handoff.
- **Session brief layout: `[brief] mode = "trimmed"` and `harness brief --mode trimmed` (RSI-008, Refs #24).** A second brief layout puts the four frozen must-have fields in a mandatory block that the budget never drops — authorization (`Auth:`: every pending approval request by id and the project contract state), the goal, the open Definition-of-Done items, and the next step from the handoff (plus a blocked task's reason and need) — while its optional lines are compressed and added only while they fit; a resumed or compacted session drops the reminder lines (`Tool:`, `Skills:`, `Method:`). The default stays the recorded layout (`mode = "default"`), byte for byte; an explicit `--mode` wins over the config file, an unknown configured value falls back to `default`, and an unknown `--mode` is a usage error. `brief::must_have_problems` returns which frozen fields a brief text lacks (the experiment's veto checker). The trimmed layout measured 25% fewer characters on a long multi-layer task and 33% on its resumed session; the hypothesis, frozen set, holdout and conclusion are in `experiments/rsi-008/`.
- **Portable task bundles: `harness task export` / `harness task import` (owner decision of
  2026-12-21, item 3: "只在 engineer home，加 task export / import").** Task records live only in the
  engineer home; there is no in-repository mirror (`handoff.in_repo` stays unimplemented, `[sync]` in a
  project is ignored) and task records are never committed. Moving one task to another machine or
  engineer is an explicit bundle — one plain JSON file, schema `harness.task.bundle/v1`:
  - `harness task export <id> [--out FILE]` writes the task record (`task.json`), the handoff
    (`HANDOFF.md`), the asks (`asks.json`, when present) and every evidence record the task references
    (`meta.json` and `output.log` inlined as base64, each file bound by a SHA-256 digest and byte count,
    plus the evidence id, project, day, exit code and head). Without `--out` the bundle goes to stdout as
    JSON, so it can be redirected. The bundle says — in the file and in the command's output — what it
    does **not** carry: leases, auth requests and grants, the focus pointer, other tasks, memory and
    lessons, inbox messages, the journal, evidence artifacts and session transcripts, the micro-change
    ledger and the EKB publish record, and the engineer's identity and policy.
  - `harness task import <bundle> [--to <engineer>] [--root PATH]` validates the whole bundle before
    writing anything: schema, task id shape, the task record itself, asks, every evidence file's size and
    SHA-256, and that each evidence summary agrees with its `meta.json`; it refuses a tampered digest, a
    missing required file, an unknown schema, an invalid id, an evidence id the bundle does not carry, a
    task id that already exists (a second import of the same bundle reports it exists and changes
    nothing), and an evidence id that already exists with different content. It re-points `root` (and
    each baseline's `place` digest) at the local checkout — the repository of the current directory —
    and requires `--root PATH` when the bundle's root does not exist on this machine; places the record
    in the receiving engineer's home (another engineer on this machine with `--to`, as `task transfer`
    does, refused cross-organization), keeps evidence ids intact and writes the evidence records into
    that engineer's `evidence/<project>/<day>/<id>/`, with the index line. Import copies: the sender's
    home is not touched.
  - The evidence index writer (`evidence::write_in`), the bundle checks and a golden case
    (`tasks-v1/task-export-import`) cover round trip, tampering, missing files, schema, id collisions,
    `--root`, `--to` and re-import.
- **`harness sync` and its help now say the truth.** The command prints that task records and handoffs
  live in the engineer home and are never committed (nothing to sync), and points at `harness task
  export` / `harness task import` to move a task; its help text and overview no longer say "Commit and
  push the task record and handoff" (and `done --no-sync` / `checkpoint --sync` say they are kept for
  compatibility only). Docs that still placed task records in `.harness/tasks/<id>/` of the repository
  (`docs/concepts.md`, `docs/configuration.md`, `docs/architecture.md`, `docs/data-organization.md`,
  `docs/authorization.md`, `docs/integrations.md`, `docs/design-brief.md`, `rust/PORTING.md`) are fixed.
- **SELL-04 follow-up: the #18 measurement stays a placeholder and the replay checks the handoff it resumes from (Refs #35).**
  The worked opportunity record and its template use `opp-20261221-parallel-verify-wait` (the id of the #34
  problem card) and cite #34 as a problem source; a new `measurement` block carries the four #34/#18 metrics
  (`wait_minutes`, `rerun_count`, `human_minutes`, `misused_result_count`) as `pending` placeholders —
  `value: null` and a note `待 #18 实测` — never as measured data. The validator refuses a placeholder that
  carries a value or lacks that note, and a `recorded` metric without a numeric value or recorded evidence
  (`measurement.<metric>.value` / `.evidence` → `evidence_required` / `blocked_effect_claim`). The replay
  now writes the scratch project contract with `harness init` and runs `harness handoff --check -t <task>`
  after every checkpoint and whenever a closed task is resumed, so a resume reads a handoff checked to be
  current and portable and still naming `opportunity_id=…`; the next task's checkpoint is written once
  across reruns. Tests: `experiments/sell-04/test_validator.py` (26 tests); docs:
  `experiments/sell-04/README.md` and the seller-workflow pack bindings.
- **Bilingual documentation (Refs #53).** Every document in the repository root (`README.md`,
  `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `AGENTS.md`, `CHANGELOG.md`) and under
  `docs/` now has a Simplified Chinese edition (`<name>.zh-CN.md`) with a language switch link at the
  top of both editions; `rust/tests/docs.rs` (`every_english_document_has_a_synced_chinese_edition`)
  fails when an edition is missing, empty, has no switch link, or its heading structure or code block
  count drifts from the English page. `experiments/` records are historical and stay English-only; the
  scope and its reason are stated in `docs/README.md`. No Rust product behaviour changed.
- **RSI-007 Gear ACE adapter experiment (`experiments/rsi-007/`, issue #23).** An external-process
  adapter drives the pinned Gear v0.2.5 ACE state machine (`rsi-gear` 0.2.5, tag `v0.2.5`, commit
  `cb89ebaf8602b613682d41e501d3e549246b8e1c`; hash-checked) over the `testing` playbook and emits
  `harness.rsi.candidate/v0` manifests that `harness rsi check` validates: an offline fixture
  (simulated, no model or network), a failure-degradation path, and a same-batch/same-model/
  same-budget comparison of a direct proposal against ACE (negative result: baseline 2/3, direct
  proposal 1/3, ACE nominated the anchor at 2/3). Nothing is added to the Rust binary or its
  dependencies.
- **Closure record — the engineer's growth record that survives a model change (item 4).** `harness done`
  now writes a `closure` line into the engineer home journal right after the task closes, built only
  from records the binary already holds: task, project, commit and close time; the session's agent and
  model (and `session.start` journal lines now carry `model`); every Definition-of-Done verdict with its
  id, source, status, evidence id, exit code and commit; counts of the task's evolve signals (hand fix,
  stall, correction, claim); stop-gate blocks; human messages attributed to the task (total, decision,
  feedback); and authorization requests/approvals/denials. Exit codes and commits live on the line so
  the facts survive evidence retention. `harness record [--period 7d|14d|30d] [--project <id>] [--json]`
  is a read-only report: per project, the current period against the previous equal-length one —
  closed tasks (exposure), per-closed-task corrections, stop-gate blocks, unsupported claims and
  decisions, each kept check's hits (blocked vs passed) from the evidence index rows labelled with the
  check id, and authorization usage. Fewer than 3 closed tasks in a period prints "not comparable";
  periods crossing a model change are reported per model, side by side, never compared across models
  as one trend. No composite score and no automatic relaxation; old journals without closure lines
  still work (closures are derived from `task.state` done lines). Docs:
  [closure record](docs/record.md).
- **Compare two harness binaries on the same task (RSI-002).** `harness rsi compare --plan <file>
  [--bins <dir>] [--out <dir>] [--only <id>] [--dry-run] [--json]` runs a baseline and a candidate
  `harness` binary on one fixture task — same start commit, prompt, model, `--max-budget-usd`
  budget and wall timeout — in a fresh headless `claude -p` session per run, each in its own
  scratch `HOME`, `HARNESS_HOME` and working copy under `--out` (the real `~/.harness` and
  agent-tool settings are never read or written). A plan (`harness.rsi.compare.plan/v1`, starter
  in `examples/rsi-compare-plan.json`) names the arms, the runs per arm and the comparisons: an
  A/A pair (one binary twice) to estimate the noise band, a known fix and a deliberately degraded
  sample. After every run the Definition-of-Done items are evaluated with the arm's binary or a
  fixed evaluator (`evaluate_with`); the report (`harness.rsi.compare.report/v1`,
  `<out>/report.json`) records per run the binary/fixture/prompt hashes, start commit, model, CLI
  version, argv, wall time, timeout, tokens and provider cost (unknown, never zero, when no
  result arrived), stop-hook refusals, denials, pending approvals and every DoD item; per arm the
  attempts as the denominator (failures and timeouts included) and item rates; per comparison an
  item-by-item diff, the `task_done`/`completed` outcomes, cost/token/wall/noise-band metrics, the
  expectation verdict and a decision. Anything that flipped between runs of one arm, any
  comparison without a two-run A/A estimate, and any metric inside the A/A range is marked
  `待复验` (exit 2); nothing is ever adopted (`adoption.auto: false`). Demonstration (A/A, the
  owner-map fix `8b4c710`, a degraded binary whose owners gate fails every cross-owner change) in
  `experiments/rsi-002/`.
- **SELL-07 market-feedback loop (`experiments/sell-07/`, issue #38).** Offline feedback loop that turns a
  round's funnel result into one Builder schedule decision and re-measures the same metric next round.
  `FREEZE.json` freezes the budget, 7-day observation window, 10 pp minimum meaningful difference,
  thresholds and stop conditions before the dry run (`frozen_at` 2026-12-21T16:54:00Z, earlier than the dry
  run's `started_at`); `rules.json` maps outcomes to named actions and owners (understanding gap →
  `change_the_message`; launch failure → `change_onboarding`; real delivery failure → `candidate_for_25`;
  no demand evidence / weak demand → `pause_expansion`; demand signal → `continue_next_round`; insufficient
  evidence → `hold_and_remeasure`), each with a counterexample. `feedback.py` checks the freeze (rules hash,
  generator hash, freeze digest, frozen paths, freeze-before-run), applies the rules (`decide`) and
  re-measures the same metric (`remeasure` → keep / revert / insufficient). On the synthetic dry run
  (SELL-06 `funnel.py` + SELL-05 `try.sh` in scratch directories) arm A converts 21/42 = 50.00 %
  (`demand_signal`), arm B 0/40 with 18 unqualified attempts (`delivery_failure`) → Builder accepts, RSI
  confirms → candidate `Q-sell07-6551e9c5` for #25 (budget unknown where not estimable, `evolve_entry`
  shaped like an `evolve queue` entry); next-round rehearsal 0/40 → 12/40 = +30.00 pp → `keep`. Synthetic
  only: market validation stays a TODO, a trial is never a purchase, nothing published or contacted, no
  telemetry; tests `experiments/sell-07/test_feedback.py` (15) and `rust/tests/sell07.rs`. No Rust core
  command changed.
- **Independent reverification of source candidates (RSI-011, issue #21).** `harness rsi reverify
  <dir> --spec <holdout.json>` runs a verifier-controlled frozen holdout fold (hidden replay seeds
  plus verifier-side shell checks) against binaries built from the candidate's base and candidate
  commits, `repeats` times paired. It reports quality (mean paired delta), noise (delta spread,
  standard error, flipped points) and extra cost (grader and build seconds, invocations), cites
  evidence ids for every run, and decides `accept` / `reject` / `insufficient-evidence` against a
  pre-declared `min_gain` and `min_repeats`. Diff screens reject hardcoding to the sample, skipping
  verification and added human burden; fold usage rotates after `rotate_after` uses; the proposer
  gets a summary without hidden ids, check ids, assertion text or evidence ids. See
  `docs/rsi-adapter.md#independent-reverification-rsi-011` and `experiments/rsi-011/`.
- **Worker record — the same work continues when the agent tool changes (ORG-02, Refs #29).**
  `harness worker init --org <id> [--owner <id>] [--round <id>]` writes `worker.json` (schema
  `harness.worker/v1`) in the engineer home: worker id, organization, owner, engineer, optional
  round, executions, deliverables and `migrated_from`. `harness worker use <tool> --version <v>
  [--model M] [--task T] [--evidence E] [--round R] [--note TEXT]` appends a versioned execution
  step (tool, version, model, task, session, evidence id, an authority digest of `engineer.toml`
  + `policy.toml`, what) and sets `current`; it never writes the authority files. `harness worker
  deliver <path> --delivery <key> [--evidence E] [--task T] [--root DIR]` records a deliverable
  content-addressed by SHA-256 under one delivery key; the same content is not added twice, changed
  content is a new revision of the same deliverable, and a second file under the key is a second
  deliverable with the same key — one delivery key is one ledger row, charged once. `harness
  worker show [--worker <name>] [--json]` reads owner, current tool, executions, deliverables, the
  budget balance from the round ledger (not copied into the record), the open items from the task
  records, and the evidence ids; `harness worker check` validates schema, ids, execution sequence
  and versions (`unknown` version is a problem), authority digest (a human edit is reported, not
  reverted), deliverables on disk, evidence ids and `over_budget` (exit 2 with the problems).
  Cross-organization access is refused (exit 4, `cross-organization access refused`): `worker
  show|check --worker`, `evidence show <id>` and `task transfer` to an engineer whose worker
  record names another organization, and `board --team` lists that engineer by name and org with
  `another organization — not shown` without reading their tasks. A home without a worker record
  has no organization, so old Engineer data reads as before; `harness worker migrate --org <id>
  [--from <dir>] [--write]` derives a v1 record from old Engineer data (`migrated_from` names the
  old file, id and name). The layer scoreboard row names the worker id when one exists. The
  demonstration `experiments/worker-01/` runs one R&D task and one non-R&D task, each executed by
  Claude Code headless then Codex CLI headless on the same record, with the migration sample
  under `experiments/worker-01/migration/`; `rust/tests/worker_record.rs` checks the sample and
  the recorded results. Docs: [worker record](docs/worker-record.md).
- **Research queue from failures, corrections and upstream changes (RSI-009, Refs #25).** `harness evolve
  queue` folds the record into ranked candidates, each with its source (evidence ids, stop-gate marks,
  message ids, commits, or an upstream pin that moved since the task's base), a hypothesis, expected impact,
  repeat count, experiment budget and falsification condition; estimates the records cannot give are
  `unknown` with the reason, never `0`. Ranking is `repeat × impact ÷ verify cost` (verify cost = median
  measured run time), unknown scores last, every entry with its reasons; `--json`, `--all`. `evolve list`
  now counts every stop-gate refusal (`stop.block` as well as `stop.stall`) and merges the marks a refusal
  reported together into one stall; refusals at the same moments merge into one queue incident (the marks
  are its evidence), a shared wall met in several tasks is one candidate, hand fixes of one command merge,
  claims of one task per day merge, the same upstream pin range merges across tasks, and a queue entry
  prints the `V-…` id of the `evolve list` candidate it is folded from. `harness evolve reject <id> --reason` takes a hypothesis out until new evidence
  appears (`--undo`); `harness evolve queue` with `--slots`, `--explore`, `--no-explore` and `--manual` holds an
  exploration share (default 20 %) and takes manual scores; `harness evolve review <id> [--round <id>]`
  compares predicted impact, verify time, tokens and cost with the economics round's settlement and the
  evidence recorded since, and keeps the review (`--list`). The historical sample and its top three are in
  `experiments/rsi-009/`.
- **Per-checkout task in hand (Refs #9, step 2).** `paths::checkout(root)` identifies a checkout by a
  short digest of its git directory (the main checkout `.git` and each linked worktree
  `.git/worktrees/<name>`), and the task in hand is stored per checkout in `tasks/focus-<checkout>`
  in the engineer home. Sibling worktrees of one repository each keep their own task in hand: hooks
  (`in_hand`, the stop gate, session start, prompt, pre-tool, pre-compact), the brief, the board, the
  clock and the commands (`verify` without `--task`, `dod`, `done`, `checkpoint`, `handoff`, `prove`,
  `task list/focus/unblock`, `economics`, leases, asks) resolve the focus of the checkout they run
  in. The `in_hand` fallback ("only active task") and the stop gate's queue (`next_in_queue`) consider
  only tasks rooted in the same checkout. `task new`, `task focus`, `task unblock`, `task done`,
  `task cancel`, `task pause` and `task transfer` update the per-checkout focus: closing, pausing or
  transferring a task clears every checkout focus that named it, and `task focus` in one checkout
  pauses only what was in hand in that checkout. The old single `tasks/focus` is still read as a
  fallback for the checkout the task it names belongs to (or the main checkout when it cannot be
  attributed) and is never trusted by a linked worktree. Backward compatible with existing engineer
  homes.
- **Per-checkout DoD state, merged under a lock (Refs #9, step 3).** The verdict cache
  (`dod-cache.json`), last verdicts (`dod-last.json`) and detected gate (`gates.json`) moved from
  `projects/<project>/` to `projects/<project>/checkouts/<checkout>/`, keyed by the checkout's git-dir
  digest: sibling worktrees of one repository no longer see or overwrite each other's cached passes,
  last verdicts or detected commands. Every write is a locked read-modify-write
  (`util::update_json`): `Evaluation::finish` merges its new receipts into the on-disk cache (newest
  200 kept), `gate_for` inserts its detected command under the lock, and `remember` replaces
  `dod-last.json` under the lock; reads stay lock-free. Existing engineer homes keep working: the old
  project-wide `dod-cache.json`, `dod-last.json` and `gates.json` are a one-time seed for the checkout
  of the task the old `dod-last.json` names (or for the main checkout when it cannot be attributed),
  are never trusted by a different checkout, and are left in place.
- **Per-checkout contracts and approvals (Refs #9, step 4).** The accepted project contract is kept per
  checkout in `contracts/<place>.json` under `checkouts/<checkout>`: `contract::stored`, `in_force`,
  `review`, `dispute` and `accept` read and write the calling checkout's record, and every write is a
  locked merge (`util::update_json`), so two checkouts accepting concurrently keep both records. Accepting
  or tightening in one worktree no longer becomes the accepted contract in a sibling; an old place-level
  record seeds only its own checkout (its recorded `root`, else the main checkout) and folds into the
  `checkouts` map on that checkout's first write. Authorization requests record the `checkout` of the
  project root they came from (omitted outside a project): `file_request` dedupes within a checkout while
  the same scenario and scope in two checkouts are two requests, `auth::pending` stays project-wide for
  `harness auth list`, and `auth::pending_for` / `requests_for` / `find_for` scope the DoD `approvals`
  item, contract retirement and refused-change lookups to the calling checkout. The three-approval
  standing-grant count and the grant stay per project (the place: the repository and its worktrees),
  because the grant covers every checkout; approvals in sibling checkouts of the same question add up to
  it. Requests from before this change have no `checkout` and belong to the main checkout. Golden cases
  `hooks-v1/pre-tool-refusal` and `hooks-v1/post-tool-grant` were re-recorded (the request record now
  carries `checkout`); the normalizer masks its digest as `<CHECKOUT>`.
- **Stop gate: a completion claim with a leftover list is refused; no-task sessions are held too
  (issue #41).** A final message that says an outcome is reached and in the same breath lists what is
  still left ("遗留", "remaining", "pending", "follow-up", "TODO left" — under a label or as a bullet)
  is no longer let through: the stop gate refuses once and requires the leftover to become structured
  — `harness task block --reason ... --need ...` on the task, or `harness task new` for the leftover,
  or the completion claim dropped. In an initialized repository a session with no task in hand is no
  escape hatch either: a stop after a completion claim is refused once and points to `harness task
  new`; the claim's evidence ids are checked against the project's own runs and commits
  (`claims::problems_in_project`), and a session that just closed a task with `harness done` is
  exempt. `harness inbox triage --kind task` now requires `--task <id>` (or `harness task new --from
  M-n`, which links the message): without one it exits 1 instead of printing a hint and exiting 0,
  and any older `task` record with no task linked stays an open item in `untriaged` and holds the
  stop like an untriaged message. New stop counters `leftover_blocks` and `no_task_blocks` follow
  the existing one-refusal rule; stalls still end the loop.
- **SELL-06 local funnel replay (`experiments/sell-06/`, issue #37).** Three versioned local JSON Lines
  formats — individual events (`harness.sell.funnel.event/v1`: campaign version, channel `x`/`github`/`unknown`,
  anonymous trial id, time, `trial_started`, qualified `task_accepted` with human minutes, `reused`, `paid`
  with evidence ref, `opt_out`), aggregated impressions and followers (`harness.sell.funnel.impressions/v1`,
  kept apart from individual events) and deletion tombstones (`harness.sell.funnel.tombstone/v1`, id hash only).
  `funnel.py` (stdlib only) validates and computes the main metric — among deduplicated users who started a
  trial in the same ISO week (UTC) and whose cohort has had 7 full days by `as_of`, the share whose first
  qualified real task was accepted within 7 days — with numerator/denominator, sample size, human minutes
  (known/unknown apart), reuse and paid evidence; unknown attribution and follower count are listed
  separately; descendants handle duplicates, out-of-order and multi-file input, missing fields (exit 1),
  zero denominator (`rate: null`, never 0 %), immature windows and campaign versions. `optout` (user-level:
  later events ignored) and `delete` (atomic rewrite + hash tombstone so late copies cannot re-enter) are
  local-file only. A deterministic synthetic sample (`samples/make_sample.py`: 102 users, 85 eligible, x
  12/48 = 25.00 % vs github 18/31 = 58.06 %, unknown 2/6) demonstrates the two-channel drop-off;
  `replay_sell06.sh` regenerates, validates and reports it; tests: `experiments/sell-06/test_funnel.py`
  (16 tests) and `rust/tests/sell06.rs`. Offline only; no Rust product code changed.
- **SELL-05 positioning, market education and one timed trial (`experiments/sell-05/`, issue #36).** Two
  expression variants for the same audience — tech leads running 2–4 coding agents in parallel worktrees:
  A teaches the reader to calculate the coordination cost of parallel agents, B shows how to locate the
  verification wait (shared seat, external lock, gate runtime). Each has a homepage hero, GitHub description,
  README first paragraph, Changelog entry and X draft (≤280 characters), all pointing at one reproducible
  trial action: `sh experiments/sell-05/try.sh` -> last line `sell05-try-ok` (build → scaled #9/#18 seat
  contention → two concurrent golden lanes with no leftover seat roots; every write in a scratch directory;
  failure keeps the logs and prints `rm -rf <scratch>`; about 15.65 s warm / 29.02 s cold on a 14-core macOS
  machine, n=1). Every performance number in the copy is bound to harness 0.2.0, a commit and an evidence id
  or recorded no-id reason in `claims.json`; hypotheses carry falsifiers and unbound numbers are refused by
  `test_materials.py`. Positioning v1 (audience, one line to remember per variant, restatement test method)
  is in `positioning.json` and `restatement-test.md`; `.github/PULL_REQUEST_TEMPLATE.md` gains "Who benefits"
  and "How to verify" lines, skippable for purely internal changes. Tests: `experiments/sell-05/test_materials.py`
  (125 checks incl. negative cases) and `rust/tests/sell05.rs`. Materials only: nothing published, no customer
  contacted, no telemetry; no Rust product code changed.
- **SELL-04 Seller workflow sample (`experiments/sell-04/`, issue #35).** A versioned opportunity record
  (`harness.sell.opportunity/v1`) links one `opportunity_id` to its audience, problem source, hypothesis,
  owner, budget, experiment, tasks, evidence, trial result, validations and decision; a stdlib-only
  validator (`validate_opportunity.py`) enforces the workflow rules: missing source returns to
  investigation, an effect claim or passed validation without recorded evidence is blocked, an
  unauthorized opportunity stays in draft, technical / user / paid validation are recorded separately
  (a simulated trial never counts as user validation), and an internal refactor may skip the market
  steps. `replay_sell04.sh` reproduces #9 → #18 → demo draft → simulated trial → next task with the
  existing `task`, `checkpoint`, `handoff`, `prove`, `ask` and `done` commands in a scratch
  `HARNESS_HOME`; a second run resumes from the handoff and creates no duplicate task or evidence.
  The seller-workflow org pack is plain files under `experiments/sell-04/pack/` (bound by
  `[packs]`/`[domains]` in the scratch site, named in the brief); no Rust product code changed.
  Tests: `experiments/sell-04/test_validator.py` (19 tests) and `rust/tests/sell04.rs`.
- **Round token and cost budgets with reconciliation (A3 accounting, Refs #17).** `harness economics
  round --id <id> --tokens <n> --cost <usd>` starts a capped experiment round (50 % RSI, 10 %
  Storyteller & Seller, 40 % Organization & Ecosystem); `--uncapped` starts a replay-only round.
  `harness economics reserve` holds a token and cost upper bound before a model call and refuses
  (exit 2) when over the cap or the session's share, when the model has no price, when the call is
  already held or settled, when usage is unknown, or when the round is replay-only; holds live in
  `calls.jsonl` so a restart cannot dispatch past the cap. `harness economics settle` records run,
  candidate, mainline, model, input/output/cache tokens and pricing version, dedupes retries and
  repeated event ids into one charge (the larger figure stands), keeps provider-billed actual cost
  apart from estimated cost, and settles unknown usage as unknown — listed apart, holding its upper
  bound, never zero — until a late event completes it or `harness economics void` writes it off;
  `harness economics release` gives an unused hold back. `harness economics reconcile` reports dedupe
  findings, actual vs estimated cost, the 50/10/40 allocation, unknown calls, each delivery's cost
  and cost per effective delivery, and the zero-delivery cases; `--offline --events <file|json|->`
  replays raw events read-only. The four reward indicators and `economics score` are unchanged.
- **Owner map gate (M4).** `.harness/project.toml` can declare `[[owners.area]]` (`owner`, `path` globs).
  A change that touches two owners or more adds an `owners` item to the Definition of Done: the handoff
  must carry an `## Owner map` section naming each owner touched (`behavior | owner | consumers | decider
  | evidence`), or the task cannot close. A project with no areas is asked nothing; `[dod] disable =
  ["owners"]` switches it off. `[dod] disable` now applies to every generic item uniformly (a per-repo
  verdict like `pushed@api` included), not only to project checks.
- **ORG-01 experiment: model-generated Org Pack drafts from one input protocol (`experiments/org-01/`).**
  One protocol (`harness.org-config/v1`: goals, people, data scope, budget, approval requirements,
  industry constraints) feeds two sample inputs — this repository's R&D and a fictional
  customer-service company — and a headless model call writes one Org Pack draft each. The drafts
  differ in seats (2 vs 3), responsibilities, acceptance and escalation, reuse an existing seat
  with a reason, list every conflict as an open question, and stay drafts (`approved: false`,
  `in_force: false`, `rev = "draft"`). `validate_pack.py` and the new integration test
  `rust/tests/org_packs.rs` hold the manifests, bodies, bindings and proposed site pins to the
  MECE rules of `docs/org-layers.md`; `protocol/review-approval.md` gives the review and approval
  steps; `sample-task/` records one worker following the draft (42.8 s first-usable, 1 human edit,
  10/10 deliverable checks). No CLI command is added.
- **RSI source candidates (schema `harness.rsi.candidate/v1`).** A code change committed in an
  independent git worktree enters review with a manifest that binds `base_sha`, `candidate_sha`,
  `diff_sha256`, hypothesis, evidence, `allowed_paths`, rollback instruction, worktree and the
  round descriptor (`harness.rsi.round/v1`) at the base commit. `harness rsi check` and
  `harness rsi adopt` refuse missing evidence, files outside `allowed_paths`, baseline drift
  (base moved, round changed), any `auto_adopt`/`auto_merge` request, and any change to the
  round's grader, permissions or budget; they never write the base branch and never merge.
  `harness rsi sample <dir>` generates a self-contained sample candidate,
  `harness rsi pr <dir> [--out PATH]` writes a reviewable PR draft, and
  `harness rsi rollback <dir>` demonstrates the rollback in a detached scratch worktree and
  proves the base tree is restored and the base branch did not move. v0 manifests keep working.
- **Replay seeds from history (RSI-001).** `harness rsi seeds` validates a seed catalog under `rsi/`
  (generator-facing cards in `rsi/seeds/`, hidden acceptance scripts and reference metadata in
  `rsi/hidden/`, splits and groups in `rsi/manifest.json`, screened-out candidates and gaps in
  `rsi/gaps.json`), prints the splits, groups and gaps, writes the blind generator bundle with
  `--blind <dir>` (opaque ids, start SHA, task, environment — refusing any reference fix, hash,
  hidden assertion or private log), and with `--verify` checks out each seed's start and fix
  commits in scratch worktrees, builds the binary in each and requires the hidden acceptance to
  fail on the start tree and pass on the fix. First batch: 4 seeds in 3 problem groups from #7, #10
  and #12 (3 exploration, 1 holdout variant); the pipeline is validated, no generalization claim.
  See [`rsi/README.md`](rsi/README.md) and [`docs/rsi-adapter.md`](docs/rsi-adapter.md).
- **Multi-engineer collaboration on one machine (P7 foundation).** `harness board --team` shows every
  engineer on this machine and their open tasks, read-only. `harness task transfer <id> --to <engineer>`
  moves one open task's record (task, handoff, asks) to the receiving engineer's home; the owner changes
  and the move is on the history. `harness ask send --channel engineer --to <engineer>` delivers a draft
  ask to the other engineer's mailbox; the recipient sees it in `harness brief` and answers with
  `harness ask reply <id> "<what was done>"`, which writes the reply back to the asker's mailbox.
  `harness evidence show` reads a peer's evidence record by id on the same machine when this engineer
  has none, says whose it is, and writes nothing. Another engineer's authority and memory are still
  never touched.
- **Task layer (P5–P9).** `harness task new --layer <name|P5–P9>` and `harness task edit --layer` record
  the lowest ownership layer that can own the fix (`task`, `module`, `system`, `cross_org`, `platform`);
  an empty layer is left out of the record. Shown in `harness task show`, the session brief and the
  handoff's managed block.
- **Layer scoreboard (P8 evaluation).** `harness economics score --layer <name|P5–P9>` scores every task
  at that ownership layer across the engineers on this machine, read-only, holding the four reward
  indicators for the layer as a whole — the `R_layer` unit the economics page names.
- **Org technical shape** (`docs/org.md`): founder thesis, leaders vs token seats, objects, state, control loop, and honest gaps. Working brand **org**. The command line stays `harness` until the install name is migrated.
- **CC Switch ecosystem list.** `harness integrate --list` now names all 19 tools CC Switch manages. Missing ones are `contract` or `experimental`; Claude Desktop is `coexist`. None was raised to `enforced` without a live gate. Capability matrix: `docs/ecosystem-capability-matrix.md`.
- **Founder vision.** Both READMEs connect the engineering seat that ships today to the longer job: build it, find customers, sell it, and improve it.
- **dsh integration notes** now name skills roots, headless JSON, and the official hook bridges. Level stays `contract` after a 2026-12-20 probe.
- **Orca coexist notes** record a pane probe: harness session state stored the Orca pane key; Claude settings already held both hook sets.
- **Scratch test homes clear agent markers.** `CURSOR_AGENT` and the other markers no longer leak from the shell that started `cargo test` into `integrate --remove` checks.

### Changed

- **README.** Both READMEs lay out the three-tier narrative (Vision, Promise, Mechanism), the attention-vs-token thesis (Verified Value per Human Attention Hour), independent verification, the upstream/downstream Seller loop, constraint-shaped organization design, and a clear boundary between what ships in 0.2 (with install and the sixty-second walkthrough on the front page) and what is still on the roadmap. Setup detail lives in the engineering guides.
- **The shape of a final message is checked at every stop, not once.** A message that is not a pyramid
  is sent back again however many times it is offered; the stall rule, not a second free pass, is the
  way out. A paragraph below the conclusion may run to three conclusions' worth, so each layer is a
  paragraph of its own; lists, tables and quotations are left to the total budget. A new engineer gets
  the strict limits without configuring anything: conclusion 200, layer 600, five bold points (was 240
  and seven). The contract and the skill every session loads say the rules in plain words: the outcome
  in one sentence, one layer at a time, no internal name without a line of explanation.

### Fixed

- **Shared task writes keep both sessions' edits (Refs #9, write-safety slice).** Saving `task.json` now locks the record and merges this writer's changes onto what is on disk, so two sessions that loaded the same task and changed different fields no longer lose one side. Same-checkout focus writes take the same advisory lock. Journal appends stay unlocked: a concurrent append test kept every line intact. Gate slots are not part of this change; `harness verify` stays parallel across checkouts.
- **Hook scoping by repository adoption and session, inbox filtering, `AskUserQuestion` capture, and `stop_hook_active` (Fixes #64).**
  - Directories without `.harness/project.toml` no longer receive task/DoD/clock injection or stop-gate refusals (`session-start` prints at most a one-line notice; `prompt`, `stop`, `pre-compact`, and `session-end` stay out of the way), matching `CLAUDE.md` and `harness brief`.
  - Tasks record the claiming session (`Task::session`, from `HARNESS_SESSION`) when created or focused in a session; hooks only inject or hold tasks matching the current checkout/root and session (or unclaimed tasks in that checkout). `harness task detach [task] [--session <id>]` gives a session-local exit without altering global task state.
  - `inbox::strip_system_reminders` strips `<system-reminder>…</system-reminder>` blocks before logging so subagent reports and background notifications are never recorded as human messages and mixed prompts keep only the human's words.
  - `post-tool` records `AskUserQuestion` / `AskQuestion` answers into the inbox (`source = "ask-user-question"`) so answers given in question dialogs can be triaged (including `--kind stop`).
  - `stop` respects Claude Code's `stop_hook_active: true` flag and releases instead of looping infinitely.
- **Two `make verify` runs at once no longer corrupt each other.** The golden corpus replayed every
  case in a fixed seat (`/tmp/harness-golden/<case>`) and deleted and re-copied it per case, so a
  second replay in another worktree broke the first: corrupted cases, wrong failures and leaked
  `/tmp` directories. Each replay now seats every case under a private temporary root
  (`$TMPDIR/harness-golden-<pid>-<seq>/<case>`), a World removes only its own root, and the next
  replay sweeps roots whose pid is gone. Evidence ids, commits and exit codes stay bound to their
  own run. Reproduced and measured in `experiments/rsi-006/` (Refs #18).
- **`integrate` no longer rewrites a tracked file through a symlink.** With `AGENTS.md -> docs/agent-guidance/ENTRY.md`, both in git, the contract block landed in the project's own tracked document, dirtied the worktree and could break the repository's own gates. `InstructionBlock` now checks the symlink's target with `git ls-files --error-unmatch` and refuses; `--dry-run` says which tracked file it leaves alone, and `doctor` reports the obstacle instead of telling you to re-run `integrate`. A regular tracked file, or a symlink to an untracked one, is written as before.
- **The macOS notify example no longer loses notifications.** `examples/notify-desktop.sh` and the one-line example in `docs/configuration.md` read the title out of the environment with `system attribute`, and osascript fails with error -1700 for some text (a title that ends in 授权访问), so the notification was never shown. Both pass the title and the body in as arguments.
- **ZCode no longer reads as out of date.** A ZCode hook keeps its timeout in `timeoutMs`; the wiring state
  compared it with the `timeout` the other tools use, so `harness integrate zcode` rewrote the file on every
  run and `harness doctor` kept reporting the tool as out of date. `examples/policy-reinforcement.patch` adds
  a deploy-script tripwire and the `tweets` match to an existing `policy.toml`.
- The default session brief keeps pending approval IDs ahead of optional reminders. Both layouts flag any omitted IDs and point to `harness auth list` (#87).

## [0.2.0] - 2026-12-19

### Added

- **`install.sh` installs the binary.** A release is downloaded for the machine (macOS on Apple Silicon and
  Intel, Linux on x86_64 and arm64) and its checksum verified; with the Rust toolchain (1.85 or later) the
  binary is built from source instead — from a checkout, or through the same one-liner with `--source`. It
  asks nothing, so an agent can run it. `--agents` names the agent tools to wire; `--version`, `--release`
  and `--in-place` say where the binary comes from. `tests/installer.sh` runs it for real.
- **Releases**: `.github/workflows/release.yml` builds the four binaries and `SHA256SUMS` for every `v*` tag.
- `harness --help` lists every top-level command: `ask`, `bootstrap`, `tool`, `economics` and `evolve` were
  missing from the overview.
- `HARNESS_APPLICATIONS`: where app bundles are looked for (default `/Applications`).
- `HARNESS_BIN`: where the agent plugin's launcher finds the binary, when it is neither where the installer
  puts it nor on `PATH`.
- Integration landscape and RSI adapter draft (`docs/integrations-landscape.md`, `docs/rsi-adapter.md`):
  MECE planes, borrow list, peer harness coexist rules, evidence-only RSI submissions (`rust/src/rsi.rs`).
- Experimental integrate entries for Gemini CLI, OpenCode, and GitHub Copilot (skill only until a
  borrowed hook adapter is wired).
- LoopX version matrix (`loopx::SUPPORTED`) and optional read-only `status_pull`.
- OpenViking `https://` via `curl` on PATH (plain `http://` unchanged).
- Mem0 reserved as experimental `[memory] backend` (clear refusal until implemented).
- Poteto CLI: `rsi check|adopt`, `loopx status` / `version-ok`.
- `adapter_wire`: integrate Gemini/OpenCode/Copilot via agent-hooks or agentseam → `harness hook auto`.
- `hooks::normalize_borrowed_payload` for agent-hooks lifecycle events.
- `rsi::adopt` routes `check:*` through `correct`, other targets to owner-decision asks.
- LoopX / OpenViking live under `bridge/` (crate-root re-exports kept).
- Workspace crate `harness-bridge`: LoopX version matrix + OpenViking HTTP/HTTPS transport extracted.
- `harness-bridge::loopx_protocol`: todo add/show argv builders, response parsers, validation-command
  quoting, repository-identity parsing (bind/push state stays in `src/bridge/loopx.rs`).
- `harness-bridge::decode_response`: OpenViking envelope unwrap shared with the bridge.
- CI on every push and pull request: `make verify` on Linux, and the installer's tests with a build from
  source; on macOS too once the repository is public.
- `harness auth approve --always` and `approve R-… always` in the chat; `harness auth grant --like R-…`.
- Tripwire `publish.release` (a non-draft `gh release create`); `git push --mirror` and `+branch` refspecs.
- `[auth] protected_branches`, `chat_approval`, `channels`; `[stop] advance_queue`; rule keys `detect`,
  `standing`, `target`, `target_input`.
- `harness doctor` reports an unreadable record of approvals, grants that hold in every project, a damaged
  task record and a project contract in dispute.

### Changed

- **The Python is out of the product.** `make verify` is `cargo test --workspace --all-targets
  --no-fail-fast` (every part runs, whatever another part says), the installer installs the binary, and
  the plugin's `bin/harness` launches it. The Python the binary was ported from is kept verbatim under
  `legacy/` as a reference, to compare the two; nothing builds, tests or installs it. The text the binary
  ships is compiled in from `rust/data/`.
- **The documentation is tested in Rust** (`rust/tests/docs.rs`): every `harness …` it names is on the
  binary's command line (`rust/command-line.txt`, written from the grammar) with those options, links
  resolve, no machine's path and no person's address ships, what every session loads stays within its
  budget, and the examples load.
- **The golden corpus replays without recording anything first.** A case that differs because the product
  changed on purpose takes what the binary printed as its recorded result (`HARNESS_GOLDEN_ACCEPT=<case id>`),
  and a seat pins where app bundles are looked for (`HARNESS_APPLICATIONS`), so a replay says the same on
  every machine.
- **The skill is a file the binary writes.** `<tool>/skills/harness/SKILL.md` holds the skill compiled into
  the binary and ends with harness's mark, so the next harness replaces it and a file someone else wrote is
  never touched. It was a link into the checkout the binary was built from: a path that exists on no other
  machine, so an installed `harness integrate` wired no skill and `harness doctor` kept saying "not wired in".
- **The Claude Code plugin's `bin/harness` is a launcher.** It finds the installed binary — `HARNESS_BIN`,
  then the installer's place, then `PATH` — and fails open, with one line on stderr, when there is none.
- **Rust is the product.** Golden fixtures are regression captures, not a truth to match. See `rust/PORTING.md`.
- **Tripwires read a command line the way a shell runs it** — split into simple commands, looked into
  `bash -c`, `$(…)`, `ssh host '…'`, `xargs` and `find -exec` — instead of matching the text. `npm publish`
  behind `cd`, `sudo` or an option asks; the words in a commit message do not. Seven rules are detectors
  (`detect = "…"`): which branches a push rewrites, where a `DROP` goes, what a recursive delete reaches.
- **Every tripwire a line trips counts.** A standing grant for one no longer lets the rest of the line
  through; one question is asked, naming them all.
- **A standing grant made by counting is narrow**: the same command from the same directory, or for a message
  the same recipient. A rule widens that with `standing = "target"` or `"rule"`; a grant the human writes
  (`harness auth grant <scenario> --scope <label>`) covers the label. Grants counted by an earlier build no
  longer match anything: revoke them, and the next occurrence asks again.
- **A project is a repository where it lives.** Grants and approvals follow the checkout and its worktrees,
  not the name in `project.toml`; outside any repository is its own place, never "everywhere".
- **The human's commands refuse an agent's shell, terminal or not** (exit code 4): `auth approve|deny|grant|
  revoke`, `auth policy --edit`, `setup --force`, `integrate --remove`, `init --accept`. The gate also refuses
  them when handed to `script`, `expect`, `tmux`, `at`, an interpreter and the like. A chat bridge that
  relays decisions must be listed under `[auth] channels`.
- **An approval in the chat is a message of its own**, in the project it was asked in, in a session a person
  types into. "approve R-… and then deploy" is reported as not counting.
- **A task is put down on the human's word**: `task pause`, `task cancel` and switching away with
  `task focus` need the human's terminal or `--from <message id>`; the human is shown what was read as their
  word (notify event `parked`) and can take a cancelled task up again.
- **Loosening `.harness/project.toml` waits for the human**: a changed `verify`, a removed check or tripwire,
  a generic item switched off is an `owner-decision` request, and the accepted terms stay in force until it
  is approved. `harness init --accept` takes the file as it stands.
- `harness auth check` reads one argument as a whole command line.

### Removed

- `HARNESS_PYTHON` and `HARNESS_FORCE_MINITOML`: there is no interpreter any more.

### Fixed

- **Key's channel names the chat it answers.** A Key host keeps a workspace message for the web page unless
  it names the chat it is for, so an approval asked for outside a turn never reached an IM chat. The channel
  passes the chat in `HAPPYCLAW_CHAT_JID`.
- **A request that belongs to no project is answered from any chat.** Declared from a repository that carries
  no project file, it was refused from a conversation in a project — "belongs to no project, not to this
  project" — though the human there had only that chat.
- Under Python 3.15, whose `tomllib` reads TOML 1.1, harness still refuses what TOML 1.1 added (a trailing
  comma or a line break in an inline table, the `\x` and `\e` escapes, a time without seconds): a project
  file that reads on one engineer's machine reads on every other.
- A crash in the authorization gate no longer lets a built-in tripwire through; a crash in the stop gate no
  longer lets the agent go. An unreadable record of approvals refuses what needs one instead of allowing it.
- A project file or task record that cannot be read is a reason to refuse the stop, not a reason to open.
- Only this session's messages hold a stop; an unblocked task queues behind the one in hand.
- `harness dod rm` keeps the removed item and its reason on record and the closing report lists it;
  `--dod "text :: command"` is an error pointing to `--check`; a generic item cannot be removed for one task.
- A failed `pushed` item says which `git push` fixes it; `harness verify` no longer repeats its first line.
- `install.sh --uninstall` removes nothing when harness refuses to unwire.
- `install.sh` run from an unpacked archive installs by copying the files instead of failing in `git clone`;
  a newer archive, a checkout or the one-line install then takes that copy's place.
- The code is fetched beside the install directory and moved in whole: a clone or copy that fails leaves
  what was installed as it was, and nothing half-fetched behind.
- On Linux a lease on a process reads `/proc`: it no longer needs a `ps` that prints start times (a slim
  container has none; BusyBox's cannot).
- A terminal whose name Linux cut to fifteen characters (`gnome-terminal-server`) is not taken for an agent tool.
- `integrate --remove` restores every file byte for byte, mode included, and takes away what harness made.
- A file harness cannot read or write is named and left as it is; its tool is wired whole or not at all.
- One such file no longer stops the other tools; `integrate` exits 1 and says how many files were left.
- A `skills/harness` that harness did not make is left alone.
- The `@AGENTS.md` import harness adds to `CLAUDE.md` sits between its markers; the project's own is never touched.
- `--scope local` excludes `.claude/settings.local.json` in git, so the DoD item `committed` can pass.
- Hooks name this checkout's launcher by absolute path; `doctor`'s "out of date" no longer depends on PATH.
- Under a Python older than 3.9 the launcher moves to the recorded or a newer one; a dead hook is journaled.
- `doctor` checks the launcher starts with a bare PATH, counts the plugin as wiring, and names missing pieces.
- `integrate --remove --dry-run` says what would be removed.
- `harness init` refuses the engineer home, and the engineer home is never taken for a project.
- `install.sh --uninstall` finds the installation through its `.install` receipt; no `--dir`/`--bin` needed.
- `install.sh` works as `sh install.sh`, prints `--help` when piped, and finishes before reporting a wiring failure.
- Docs: a second engineer under one OS user sets `HARNESS_HOME` where its agent tools start.

## [0.1.0]

The first release: the engineer kernel.

### Added

- **Engineer and project.** `harness setup` creates an engineer (identity, policy, memory) in its own home;
  `harness init` adopts a repository and finds its verification command.
- **Tasks with a Definition of Done.** Priority by urgent × important, deadlines, a queue with one task in
  hand; generic items, project items and task items decided by commands, attestations or waivers; results
  cached against the working tree; `harness done` closes only when everything passes and records the commit
  and the evidence.
- **The stop gate.** With hooks installed, ending a turn with open items is refused; repeated stops without
  progress end in `stalled` and a notification.
- **Authorization.** Six scenarios for what cannot be undone, twenty-one built-in tripwires, requests the
  human answers in the chat or a terminal, standing grants after three approvals in a row, a policy file to
  tune all of it, and `harness auth withdraw` for a question that is no longer needed.
- **Evidence.** `harness verify` and `harness prove` record command, output, exit code and commit; kept at
  least 90 days.
- **The clock.** Time modes (blitz, sprint, standard, deep) that change parallelism, depth of verification
  and how long to wait for an approval; the time on every message.
- **Handoff.** A per-task document committed with the code, with a portability check.
- **Front desk.** Every message from the human is logged and triaged.
- **Model tiers.** Roles mapped to tiers mapped to any agent CLI and model; `harness delegate` for work
  orders; `harness drive` to hold a headless agent on a task.
- **Memory and lessons.** Long memory per engineer; a lesson that recurs becomes a check.
- **Leases and reclamation.** `harness lease` and `harness gc`.
- **Reports.** Conclusion-first skeletons for eight audiences, and a lint.
- **Method.** Fifteen playbooks and six templates.
- **Integrations.** Claude Code (hooks, skill, plugin), Codex CLI, ZCode, Qoder, MiniMax Code, dsh and any
  `AGENTS.md` reader; bridges to LoopX and OpenViking; coexistence with Orca and CC Switch; a Key channel.
- **One-command install** and uninstall (`install.sh`), and `harness doctor`.

[Unreleased]: https://github.com/Danceiny/harness/compare/v0.2.32...HEAD
[0.2.32]: https://github.com/Danceiny/harness/compare/v0.2.31...v0.2.32
[0.2.31]: https://github.com/Danceiny/harness/compare/v0.2.30...v0.2.31
[0.2.30]: https://github.com/Danceiny/harness/compare/v0.2.29...v0.2.30
[0.2.29]: https://github.com/Danceiny/harness/compare/v0.2.28...v0.2.29
[0.2.28]: https://github.com/Danceiny/harness/compare/v0.2.27...v0.2.28
[0.2.27]: https://github.com/Danceiny/harness/compare/v0.2.26...v0.2.27
[0.2.26]: https://github.com/Danceiny/harness/compare/v0.2.25...v0.2.26
[0.2.25]: https://github.com/Danceiny/harness/compare/v0.2.24...v0.2.25
[0.2.24]: https://github.com/Danceiny/harness/compare/v0.2.23...v0.2.24
[0.2.23]: https://github.com/Danceiny/harness/compare/v0.2.22...v0.2.23
[0.2.22]: https://github.com/Danceiny/harness/compare/v0.2.21...v0.2.22
[0.2.21]: https://github.com/Danceiny/harness/compare/v0.2.20...v0.2.21
[0.2.20]: https://github.com/Danceiny/harness/compare/v0.2.19...v0.2.20
[0.2.19]: https://github.com/Danceiny/harness/compare/v0.2.18...v0.2.19
[0.2.18]: https://github.com/Danceiny/harness/compare/v0.2.17...v0.2.18
[0.2.17]: https://github.com/Danceiny/harness/compare/v0.2.16...v0.2.17
[0.2.16]: https://github.com/Danceiny/harness/compare/v0.2.15...v0.2.16
[0.2.15]: https://github.com/Danceiny/harness/compare/v0.2.14...v0.2.15
[0.2.14]: https://github.com/Danceiny/harness/compare/v0.2.13...v0.2.14
[0.2.13]: https://github.com/Danceiny/harness/compare/v0.2.12...v0.2.13
[0.2.12]: https://github.com/Danceiny/harness/compare/v0.2.11...v0.2.12
[0.2.11]: https://github.com/Danceiny/harness/compare/v0.2.10...v0.2.11
[0.2.10]: https://github.com/Danceiny/harness/compare/v0.2.9...v0.2.10
[0.2.9]: https://github.com/Danceiny/harness/compare/v0.2.8...v0.2.9
[0.2.8]: https://github.com/Danceiny/harness/compare/v0.2.7...v0.2.8
[0.2.7]: https://github.com/Danceiny/harness/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/Danceiny/harness/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/Danceiny/harness/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/Danceiny/harness/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/Danceiny/harness/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/Danceiny/harness/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/Danceiny/harness/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/Danceiny/harness/releases/tag/v0.2.0
[0.1.0]: https://github.com/Danceiny/harness/releases/tag/v0.1.0
