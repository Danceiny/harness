---
name: rd-experiments
kind: domain
scope: custom
extends: [review-gate, data-boundaries]
load_when: when proposing, running, or reviewing an experiment such as an RSI round
---
# harness R&D Experiments

- An experiment in Danceiny/harness ships as a reviewable artifact under `experiments/` with the question, command, inputs, captured output, and revision, and passes the shared review gate.
- No experiment is announced as a result until a second seat has reviewed the artifact and rerun the command.
- An experiment may read only the repository, `docs/`, `rust/`, `experiments/`, and `CHANGELOG.md`; the issue tracker and real `~/.harness` homes are off limits until the owner answers the open data question.
- Each round states its model-spend estimate up front and pauses if it would push monthly spend past the unresolved budget question.
- See `bindings/experiment-scope.md` for the allowed read paths and `bindings/data-unknowns.md` for the unresolved data questions.
