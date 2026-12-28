# M3 route-checkpoint replay (issue #257)

**Conclusion:** over 337 Claude Code session transcripts on one machine, the repeated-command trigger of the
route note fired **0** times: no command failed three times in a row without a file edit in between. The
first pass, which did not deduplicate tool results, reported 5 notes; all five came from the same tool call
echoed 3–4 times in the transcript (interrupted or denied calls), and deduplicating by `tool_use_id` removed
every one.

Read-only, offline, standard-library Python only: nothing here writes to the transcripts or the real
harness home. `replay.py` mirrors the rules in `rust/src/hooks.rs`:

- tool calls are deduplicated by `tool_use_id`;
- a failure is a `tool_result` with `is_error` true;
- the command is whitespace-normalized and digested (SHA-256, first 16 hex characters);
- an edit tool (`Edit`, `Write`, `MultiEdit`, `NotebookEdit`, `write_file`, `edit_file`, `apply_patch`)
  between two failures starts a new run; a pass of the same command clears its run;
- the note fires once per run at 3 consecutive failures.

```sh
python3 experiments/m3-route-replay/replay.py --json experiments/m3-route-replay/results.json
```

## What was run

On 2026-12-28 on macOS, over `~/.claude/projects/*/*.jsonl` (337 transcripts):

| Measure | Value |
|---|---|
| Transcripts | 337 |
| Bash successes (distinct tool calls) | 120,248 |
| Bash failures (`is_error`) | 1,760 |
| Edit calls | 11,379 |
| Notes | 0 |
| Sessions with a note | 0 |

The time trigger was not replayed: transcripts carry no task deadline or checkpoint, so the ratio cannot be
computed from them.

## What this cannot show

The transcripts are one machine's records with no reviewer labels, so zero notes is evidence that the
repeated-command trigger is quiet, not evidence that it is right. There is no baseline for the false-alarm
rate yet. The results are in `results.json`.
