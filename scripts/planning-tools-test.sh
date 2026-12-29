#!/bin/sh
# The two optional Python tools have offline tests. Like the other Python
# examples, they don't add a runtime requirement to the Rust distribution.
set -eu
cd "$(dirname "$0")/.."
if ! command -v python3 >/dev/null 2>&1; then
    echo "python3 unavailable: planning tool tests skipped" >&2
    exit 0
fi
failed=0
python3 -B examples/plan-adapter/test_adapter.py || failed=1
python3 -B experiments/plan-quality/test_evaluate.py || failed=1
exit "$failed"
