# Task A (R&D): cap the retry backoff in `retry.py`

You are the worker of the `harness-rd` organization, working in this repository (workspace root =
your current directory). The repo has `.harness/project.toml` (gate: `sh check.sh`), `retry.py`
and `test_retry.py`.

## Goal

`retry.backoff(attempt)` currently returns `2 ** (attempt - 1)` with no cap. Change it so the wait
doubles per attempt and is capped at 8 seconds: attempts 1..5 give `[1, 2, 4, 8, 8]`. Keep the
docstring accurate (it must mention "retry").

## How to work (follow the harness kernel, in this order)

1. Read `HANDOFF.md` in the task directory named in your order (the harness task record) and the
   `task.json` beside it. If the handoff says what the previous execution did, continue from there.
2. Do the change in `retry.py` (and `test_retry.py` if needed). Run `sh check.sh` to see it pass.
3. Record what you did with the `harness` command on PATH:
   - `harness prove --label rd-step -- sh check.sh` — keep the evidence id it prints;
   - `harness checkpoint -m "<what you did · decision · what is next>"`;
   - `harness worker use <your tool name> --version "<your version>" --model "<your model>" --evidence <evidence id> --note "<one line: what this step did>"`.
   The dispatcher records the execution (`harness worker use`) and the deliverable
   (`harness worker deliver`) in the worker record after you finish, from your transcript and the
   evidence store; do not call those two commands yourself. Run only `harness prove` and
   `harness checkpoint`.
4. Reply with one short paragraph: the evidence id, and what remains.

Do not commit, push, or close the task. Do not touch any file outside this directory.
