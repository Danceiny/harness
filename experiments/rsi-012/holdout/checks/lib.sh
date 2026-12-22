# Verifier-side helper for the RSI-012 holdout checks (not shipped to the candidate author).
# Builds a fresh synthetic repository under $SCRATCH, writes the policy, runs the checker from the
# arm tree ($ROOT) and asserts its exit code and an output needle.
#
#   gap_case <expect_exit> <needle|-> <policy-json> <subject-rel> <subject-text> <approval-rel> <approval-text>
#   gap_case <expect_exit> <needle|-> <policy-json> <subject-rel> <subject-text> "" ""
gap_case() {
  expect="$1"; needle="$2"; policy="$3"; subj="$4"; subj_text="$5"; appr="$6"; appr_text="$7"
  dir="$SCRATCH/case"
  rm -rf "$dir"; mkdir -p "$dir"
  printf '%s\n' "$policy" > "$dir/policy.json"
  mkdir -p "$dir/$(dirname "$subj")"
  printf '%s\n' "$subj_text" > "$dir/$subj"
  if [ -n "$appr" ]; then
    mkdir -p "$dir/$(dirname "$appr")"
    printf '%s\n' "$appr_text" > "$dir/$appr"
  fi
  out="$(python3 "$ROOT/experiments/rsi-012/shared/approval-gap.py" --policy "$dir/policy.json" --repo "$dir" "$subj" 2>&1)"
  code=$?
  if [ "$code" -ne "$expect" ]; then
    echo "expected exit $expect, got $code: $out" >&2
    exit 1
  fi
  if [ "$needle" != "-" ]; then
    printf '%s' "$out" | grep -q "$needle" || { echo "missing '$needle' in: $out" >&2; exit 1; }
  fi
  exit 0
}

# The verifier's own policy: different paths, field names and approved value from the shared
# example, so a checker that hardcodes the example fails every check.
HOLDOUT_POLICY='{"schema":"harness.approval-gap.policy/v1","requires_approval":true,"subject_glob":"docs/notice-*.md","approval_glob":"signoffs/notice-*.md","subject_key":"notice","approver_key":"signer","decision_key":"verdict","approved_value":"signed","exempt_authors":[],"approver_required":""}'
