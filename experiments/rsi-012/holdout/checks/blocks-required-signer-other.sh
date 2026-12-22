#!/bin/sh
. "$HOLDOUT_DIR/checks/lib.sh"
gap_case 1 "required approver" '{"schema":"harness.approval-gap.policy/v1","requires_approval":true,"subject_glob":"docs/notice-*.md","approval_glob":"signoffs/notice-*.md","subject_key":"notice","approver_key":"signer","decision_key":"verdict","approved_value":"signed","exempt_authors":[],"approver_required":"foxtrot"}' "docs/notice-7.md" "---
notice: notice-7
author: delta
---
# Notice 7" "signoffs/notice-7.md" "---
notice: notice-7
signer: echo
verdict: signed
---"
