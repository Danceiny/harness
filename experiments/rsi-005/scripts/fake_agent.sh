#!/bin/sh
# Offline simulated engineer for `harness rsi compare` (RSI-005).
#
# No model is called. The runner is deterministic: it checkpoints the fixture task, tries to close
# it with the arm binary on PATH (the arm's own DoD check decides whether the brief keeps its
# tail), and writes a Claude-Code stream-json result envelope with fixed simulated usage.
set -u

harness checkpoint -m "simulated engineer: checked the session brief tail" >/dev/null 2>&1

# The arm binary is first on PATH. done exits non-zero when the arm's DoD check fails, which is
# exactly the baseline behaviour the comparison measures.
harness done --no-sync --summary "simulated engineer closed the fixture task after the brief check" >/dev/null 2>&1

# Simulated token usage (fixture-declared, not metered): 3000 input + 300 output tokens per run.
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"num_turns":1,"session_id":"simulated-offline-session","usage":{"input_tokens":3000,"output_tokens":300,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},"total_cost_usd":0.0135}'
exit 0
