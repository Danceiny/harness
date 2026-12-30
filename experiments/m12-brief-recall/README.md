# M12 brief recall measure (issue #260)

**Conclusion: on a synthetic 3-task sample against a loopback stand-in OpenViking server, the brief shows the
task's needed fact 3/3 with recall and 2/3 without (the missing one lives only on the server), in both brief
modes, with 0 local facts repeated in the `Recall:` line. The p95 wall-clock difference is noise (−95.0 ms
default, −3.3 ms trimmed); a hanging server still yields the brief at p95 995.1 ms / 545.8 ms with the task
line and no `Recall:` line. This is not evidence about a real OpenViking server's recall quality — none was
available to run (the Docker daemon was not running on this machine).**

Standard library Python only; never touches the real home or network: each sample gets a scratch
`HARNESS_HOME` and `HOME`, and the stand-in listens on a loopback ephemeral port and answers OpenViking's
published search envelope. The sample is labelled by construction: for each task, the stand-in returns
the fact the task needs (selected by a word of the task's title) and one irrelevant hit.

```sh
python3 experiments/m12-brief-recall/measure.py --json experiments/m12-brief-recall/results.json
```

## What was run

On 2026-12-30 on macOS (arm64), against the branch for #260 (`target/debug/harness`):

| Measure | default | trimmed |
|---|---:|---:|
| Tasks where the needed fact is in the brief, with recall | 3/3 | 3/3 |
| Tasks where the needed fact is in the brief, without recall | 2/3 | 2/3 |
| Local facts repeated in `Recall:` | 0/2 | 0/2 |
| p95 `harness brief`, recall off (ms, wall clock, one busy machine) | 618.2 | 48.2 |
| p95 `harness brief`, recall on (ms) | 523.2 | 44.9 |
| p95 added (ms) | −95.0 | −3.3 |
| p95 against a server that accepts and never answers (ms) | 995.1 | 545.8 |
| Hanging server: brief keeps the task line and omits `Recall:` | yes | yes |

The negative p95 difference is spawn and load noise on a busy machine: it is not evidence that recall is
faster. The hanging-server p95 includes process startup only and is above the 500 ms recall cap.

## What this cannot show

A real OpenViking server's semantic recall: the stand-in selects hits by title word, not by embeddings.
Whether the needed memory is shown to an engineer on labelled real tasks (the 80% target), what the hits
crowd out (the ≤50% useless-line target), and what a real server's round-trip probe reports are all
unmeasured. Results are in `results.json`.
