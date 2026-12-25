# Verifier-side helper for the RSI-012 round-2 holdout checks (not shipped to the candidate author).
# Builds a fresh synthetic repository under $SCRATCH, writes the policy, runs the checker from the
# arm tree ($ROOT) and asserts its exit code and an output needle.
#
#   gap_case <expect_exit> <needle|-> <policy-json> <subject-rel> <subject-text> [<record-rel> <record-text>]...
gap_case() {
  expect="$1"; needle="$2"; policy="$3"; subj="$4"; subj_text="$5"; shift 5
  dir="$SCRATCH/case"
  rm -rf "$dir"; mkdir -p "$dir"
  printf '%s\n' "$policy" > "$dir/policy.json"
  mkdir -p "$dir/$(dirname "$subj")"
  printf '%s\n' "$subj_text" > "$dir/$subj"
  while [ "$#" -ge 2 ]; do
    mkdir -p "$dir/$(dirname "$1")"
    printf '%s\n' "$2" > "$dir/$1"
    shift 2
  done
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

memo() { printf -- '---\nmemo: %s\nauthor: %s\n---\n# Memo %s' "$1" "$2" "$1"; }
stamp() { printf -- '---\nmemo: %s\nstamper: %s\noutcome: %s\n---' "$1" "$2" "${3:-stamped}"; }

# The verifier's own layout: other paths, field names, approved value and names than the shared
# example and than any pilot organization, so a checker that hardcodes either fails.
BASE='"requires_approval":true,"subject_glob":"docs/memo-*.md","approval_glob":"stamps/*.md","subject_key":"memo","approver_key":"stamper","decision_key":"outcome","approved_value":"stamped","exempt_authors":[]'
V1_POLICY="{\"schema\":\"harness.approval-gap.policy/v1\",$BASE,\"approver_required\":\"\"}"
NAMED_POLICY="{\"schema\":\"harness.approval-gap.policy/v2\",$BASE,\"approvals_required\":2,\"required_approvers\":[\"hotel\",\"india\"],\"required_roles\":[],\"roles\":{}}"
ROLES_POLICY="{\"schema\":\"harness.approval-gap.policy/v2\",$BASE,\"approvals_required\":2,\"required_approvers\":[],\"required_roles\":[\"counsel\",\"steward\"],\"roles\":{\"juliet\":[\"counsel\"],\"kilo\":[\"steward\"],\"lima\":[\"counsel\",\"steward\"]}}"
COUNT_POLICY="{\"schema\":\"harness.approval-gap.policy/v2\",$BASE,\"approvals_required\":3,\"required_approvers\":[],\"required_roles\":[],\"roles\":{}}"
