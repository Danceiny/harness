#!/bin/sh
# SELL-06 local funnel replay (issue #37): regenerate the synthetic sample in a scratch
# directory, check it is byte-identical to the committed sample, validate and compute the
# funnel report (JSON + Markdown) there. Offline only: no network, no publishing, no
# customer contact, no telemetry; nothing touches the real ~/.harness (the funnel script
# reads only the files named on its command line).
#
# Usage:
#   sh experiments/sell-06/replay_sell06.sh [--out DIR] [--as-of TS]
#
# --out    scratch directory (default: a mktemp directory); the committed sample is never modified
# --as-of  observation time for the main metric (default: 2026-12-21T12:00:00Z, the sample's date)
#
# Exit 0 when the sample regenerates identically, validates and the report's main metric
# has the expected shape; 1 otherwise.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd -P)"
OUT=""
AS_OF="2026-12-21T12:00:00Z"
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    --as-of) AS_OF="$2"; shift 2 ;;
    *) echo "replay_sell06: unknown argument $1" >&2; exit 2 ;;
  esac
done
if [ -z "$OUT" ]; then OUT="$(mktemp -d "${TMPDIR:-/tmp}/sell06-replay.XXXXXX")"; fi
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd -P)"

python3 "$HERE/samples/make_sample.py" --out "$OUT/samples" >/dev/null
for name in events.jsonl impressions.jsonl; do
  if ! cmp -s "$OUT/samples/$name" "$HERE/samples/$name"; then
    echo "replay_sell06: regenerated $name differs from the committed sample" >&2
    exit 1
  fi
done

python3 "$HERE/funnel.py" validate --events "$HERE/samples/events.jsonl" --impressions "$HERE/samples/impressions.jsonl" > "$OUT/validation.json"
python3 "$HERE/funnel.py" report --events "$HERE/samples/events.jsonl" --impressions "$HERE/samples/impressions.jsonl" \
  --as-of "$AS_OF" --out "$OUT/report.json" --md "$OUT/report.md" > /dev/null
python3 - "$OUT/report.json" "$OUT" "$AS_OF" <<'PY'
import json, sys
report_path, out, as_of = sys.argv[1:4]
doc = json.load(open(report_path, encoding="utf-8"))
m = doc["metric"]
x, gh, unk = (m["by_channel"][c] for c in ("x", "github", "unknown"))
assert doc["ok"] is True and doc["as_of"] == as_of, doc["as_of"]
assert m["status"] == "ok" and m["reason"] is None, m
assert (m["numerator"], m["denominator"]) == (32, 85) and m["rate"] == 0.3765, m
assert (x["numerator"], x["denominator"], x["rate"]) == (12, 48, 0.25), x
assert (gh["numerator"], gh["denominator"], gh["rate"]) == (18, 31, 0.5806), gh
assert (unk["numerator"], unk["denominator"], unk["rate"]) == (2, 6, 0.3333), unk
assert m["sample_size"] == 102 and m["immature_users"] == 17, m
assert m["human_minutes"]["known"] == 32 and m["human_minutes"]["unknown"] == 0 and m["human_minutes"]["total"] == 793, m["human_minutes"]
assert m["reuse"] == {"users": 24, "events": 50}, m["reuse"]
assert m["paid_evidence"] == {"users": 3, "records": 3, "amount_usd": 58.0, "unknown_amount_records": 1}, m["paid_evidence"]
assert doc["follower_count"]["by_channel"] == {"x": 1265, "github": 410, "unknown": None}, doc["follower_count"]
assert doc["channels"]["x"]["impressions"]["value"] == 48000 and doc["channels"]["github"]["impressions"]["value"] == 3200, doc["channels"]
q = doc["data_quality"]
assert q["duplicate_event_ids"] == 2 and q["duplicate_impression_record_ids"] == 1, q
assert q["after_opt_out_ignored"] == 2 and q["events_after_as_of"] == 1, q
assert q["input_order"] == "out_of_order" and q["qualified_after_window"] == 1 and q["unqualified_task_accepted"] == 16, q
print("sell06-replay-ok as_of=%s main=%d/%d=%.4f x=%d/%d=%.4f github=%d/%d=%.4f unknown=%d/%d=%.4f sample_size=%d immature=%d human_minutes=%s reuse=%d/%d paid=%d/%s followers=%s out=%s" % (
    doc["as_of"], m["numerator"], m["denominator"], m["rate"],
    x["numerator"], x["denominator"], x["rate"],
    gh["numerator"], gh["denominator"], gh["rate"],
    unk["numerator"], unk["denominator"], unk["rate"],
    m["sample_size"], m["immature_users"], m["human_minutes"]["total"],
    m["reuse"]["users"], m["reuse"]["events"], m["paid_evidence"]["users"], m["paid_evidence"]["amount_usd"],
    json.dumps(doc["follower_count"]["by_channel"], sort_keys=True), out,
))
PY
