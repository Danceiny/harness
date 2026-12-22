#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 0 "approved" '{"schema":"harness.approval-gap.policy/v1","requires_approval":true,"subject_glob":"docs/notice-*.md","approval_glob":"signoffs/notice-*.md","subject_key":"notice","approver_key":"signer","decision_key":"verdict","approved_value":"signed","exempt_authors":[],"approver_required":"foxtrot"}' "docs/notice-8.md" "---
notice: notice-8
author: delta
---
# Notice 8" "signoffs/notice-8.md" "---
notice: notice-8
signer: foxtrot
verdict: signed
---"
