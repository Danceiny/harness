#!/bin/sh
# Optional live OpenViking probe. Skips unless OPENVIKING_URL is set.
# Example:
#   docker run -d --name openviking -p 1933:1933 \
#     -v "$HOME/.openviking:/app/.openviking" \
#     ghcr.io/volcengine/openviking:latest
#   export OPENVIKING_URL=http://127.0.0.1:1933
#   export OPENVIKING_API_KEY=…
#   sh rust/tests/openviking_live.sh
set -euo pipefail
if [ -z "${OPENVIKING_URL:-}" ]; then
  echo "openviking_live: skip (set OPENVIKING_URL to run)"
  exit 0
fi
ROOT=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$ROOT/rust"
cargo build -q
BIN="${ROOT}/target/debug/harness"
SCRATCH=$(mktemp -d "${TMPDIR:-/tmp}/ov-live.XXXXXX")
cleanup() { rm -rf "$SCRATCH"; }
trap cleanup EXIT
export HARNESS_HOME="$SCRATCH/home"
mkdir -p "$HARNESS_HOME/engineers/default"
cat >"$HARNESS_HOME/engineers/default/engineer.toml" <<EOF
[memory]
backend = "openviking"
[memory.openviking]
url = "${OPENVIKING_URL}"
timeout_seconds = 8
EOF
# Library probe via a tiny rust one-off is heavy; curl health first, then ask describe through doctor path.
code=$(curl -sS -o "$SCRATCH/health.json" -w "%{http_code}" --max-time 8 "${OPENVIKING_URL%/}/health" || true)
if [ "$code" != "200" ]; then
  echo "openviking_live: /health returned HTTP ${code:-none}" >&2
  exit 1
fi
grep -q healthy "$SCRATCH/health.json" || {
  echo "openviking_live: /health body missing healthy" >&2
  cat "$SCRATCH/health.json" >&2
  exit 1
}
# The round trip: `harness doctor` (or `integrate openviking`) writes a marked fact and must find it again.
round_trip=$(HARNESS_HOME="$HARNESS_HOME" "$BIN" integrate openviking 2>&1 || true)
printf '%s\n' "$round_trip" | grep -q 'round trip: ok' || {
  echo "openviking_live: round trip failed" >&2
  printf '%s\n' "$round_trip" >&2
  exit 1
}
echo "openviking_live: ok against ${OPENVIKING_URL} ($("$BIN" version 2>/dev/null || echo harness)) — $(printf '%s\n' "$round_trip" | grep 'round trip: ok')"

