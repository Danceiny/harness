#!/bin/sh
# V05 (#127) offline blind replay: freeze check -> 12 holdout cases x 2 independent rounds
# -> repair scenario -> summary. Runs only the executor-side evaluate() from an isolated
# directory (no verifier/ files) and compares with the verifier-only answer key.
#
#   sh experiments/idv/verifier/blind.sh
#
# Offline synthetic pilot: probe, identities and clock are simulated. Not a real sign-off.
# Prints one assertable last line: `idv-blind-ok cases=12 rounds=2 hits=24/24`.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
PY="${IDV_PYTHON:-python3}"
if ! "$PY" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 9) else 1)' >/dev/null 2>&1; then
  for candidate in /opt/homebrew/bin/python3 "$HOME/.local/bin/python3" /usr/bin/python3; do
    if [ -x "$candidate" ] && "$candidate" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 9) else 1)' >/dev/null 2>&1; then
      PY="$candidate"
      break
    fi
  done
fi
export PYTHONDONTWRITEBYTECODE=1

CHECK_OUT="$("$PY" -B "$HERE/freeze.py" check 2>&1)" || {
  echo "idv-blind-failed reason=freeze-check" >&2
  echo "$CHECK_OUT" >&2
  exit 1
}
case "$CHECK_OUT" in
  idv-freeze-ok*) echo "$CHECK_OUT" ;;
  *) echo "idv-blind-failed reason=freeze-check" >&2; echo "$CHECK_OUT" >&2; exit 1 ;;
esac

OUT_DIR="$HERE/results"
if [ "${1:-}" = "--no-write" ]; then
  "$PY" -B "$HERE/blind.py" --python "$PY" --no-write
else
  "$PY" -B "$HERE/blind.py" --python "$PY" --out-dir "$OUT_DIR"
fi
