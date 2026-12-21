---
name: make-verify
kind: stack
load_when: when running, changing, or reporting the verification gate
---
# make verify

`make verify` is the single verification gate for the repository.

- Run `make verify` before requesting review and report its exit code and full output.
- The command covers formatting, build, tests, and the golden corpus; do not replace it with a narrower command.
- Changes to the `Makefile` or to what `make verify` runs are themselves gated by `make verify` and a second-seat review.
- If `make verify` cannot run in the environment, stop and escalate rather than skipping it.
