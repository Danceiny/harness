#!/usr/bin/env python3
"""Build inputs/sources.json for SELL-02 (issue #33): every measured upstream fact the cost
model, comparison, payback grid and asset inventory cite, each bound to the file it is read
from and how to read it. Run from the repository root:

    python3 experiments/sell-02/build_sources.py

Deterministic: running it again writes the same file while the upstream experiments are
unchanged. sell02.py validate re-reads every source and refuses the run when a stored value
differs from the upstream file. Standard library only; never touches the network or ~/.harness.
"""
import argparse
import json, pathlib, re, sys
sys.dont_write_bytecode = True
from manifest_reader import loads as read_manifest

HERE = pathlib.Path(__file__).resolve().parent
repo = HERE.parent.parent

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--out', default=str(HERE / 'inputs' / 'sources.json'), help='where to write sources.json')
args = parser.parse_args()

def resolve(doc, pointer):
    cur = doc
    if pointer in ('', '/'):
        return cur
    for token in pointer.lstrip('/').split('/'):
        token = token.replace('~1', '/').replace('~0', '~')
        if isinstance(cur, list):
            cur = cur[int(token)]
        else:
            cur = cur[token]
    return cur

facts = []
_fact_ids = set()


def add_fact(rec):
    if rec["id"] in _fact_ids:
        return
    _fact_ids.add(rec["id"])
    facts.append(rec)



def jf(fid, rel, ptr, op="value"):
    add_fact({"id": fid, "op": op, "source": rel, "pointer": ptr})

def tf(fid, rel, needle):
    add_fact({"id": fid, "op": "text_contains", "source": rel, "needle": needle})

def rx(fid, rel, pattern):
    add_fact({"id": fid, "op": "text_regex", "source": rel, "pattern": pattern})

def sf(fid, rel, section):
    add_fact({"id": fid, "op": "markdown_section_rows", "source": rel, "section": section})

def pf(fid, rel, field):
    add_fact({"id": fid, "op": "path_stats", "source": rel, "field": field})

def lf(fid, rel):
    add_fact({"id": fid, "op": "line_count", "source": rel})

def tmf(fid, rel, ptr, op="value"):
    add_fact({"id": fid, "op": "toml_" + op, "source": rel, "pointer": ptr})

# ---- ORG-01 JSON facts ----
jf("org01.harness_rd.cost_usd", "experiments/org-01/results/harness-rd.response.json", "/total_cost_usd")
jf("org01.harness_rd.duration_ms", "experiments/org-01/results/harness-rd.response.json", "/duration_ms")
jf("org01.harness_rd.num_turns", "experiments/org-01/results/harness-rd.response.json", "/num_turns")
jf("org01.pinecone_desk.cost_usd", "experiments/org-01/results/pinecone-desk.response.json", "/total_cost_usd")
jf("org01.pinecone_desk.duration_ms", "experiments/org-01/results/pinecone-desk.response.json", "/duration_ms")
jf("org01.pinecone_desk.num_turns", "experiments/org-01/results/pinecone-desk.response.json", "/num_turns")
jf("org01.sample_task.cost_usd", "experiments/org-01/sample-task/result.summary.json", "/total_cost_usd")
jf("org01.sample_task.wall_s", "experiments/org-01/sample-task/result.summary.json", "/wall_s")
jf("org01.sample_task.first_usable_wall_s", "experiments/org-01/sample-task/result.summary.json", "/first_usable_wall_s")
jf("org01.sample_task.num_turns", "experiments/org-01/sample-task/result.summary.json", "/num_turns")
jf("org01.validate_pack.duration_s", "experiments/org-01/results/evidence/E-20261221-047614.meta.json", "/duration_s")
jf("org01.validate_pack.exit_code", "experiments/org-01/results/evidence/E-20261221-047614.meta.json", "/exit_code")

# ---- ORG-01 text facts via regex on README / REPORT ----
R01 = "experiments/org-01/README.md"
rx("org01.pinecone_desk.failed_attempt_cost_usd", R01, r"`pinecone-desk`, budget 3\.00, file-writing flow \| [^|]+ \| ([0-9.]+) \|")
rx("org01.harness_rd.failed_debug_probe_cost_usd", R01, r"debug probe \([^)]*\) \| [^|]+ \| ([0-9.]+) \|")
rx("org01.harness_rd.failed_schema_flow_cost_usd", R01, r"`harness-rd`, budget 3\.00, schema-output flow \| [^|]+ \| ([0-9.]+) \|")
rx("org01.total_model_spend_usd", R01, r"Total recorded model spend: \*\*([0-9.]+) USD\*\*")
rx("org01.harness_rd.success_cost_usd_readme", R01, r"`harness-rd`, budget 3\.00, file-writing flow \| [^|]+ \| ([0-9.]+) \|")
rx("org01.pinecone_desk.success_cost_usd_readme", R01, r"`pinecone-desk`, budget 6\.00, file-writing flow \| [^|]+ \| ([0-9.]+) \|")
tf("org01.sample_task.human_edits", "experiments/org-01/sample-task/REPORT.md", "| Human edits | **1** —")
tf("org01.sample_task.deliverable_check", "experiments/org-01/sample-task/REPORT.md", "10/10 pass")
sf("org01.review_edits.harness_rd", "experiments/org-01/results/review-edits.md", "## harness-rd (raw → reviewed)")
sf("org01.review_edits.pinecone_desk", "experiments/org-01/results/review-edits.md", "## pinecone-desk (raw → reviewed)")
for name, key in (("harness-rd", "harness_rd"), ("pinecone-desk", "pinecone_desk")):
    base = "experiments/org-01/drafts/" + name
    pf(f"org01.{key}.files", base, "files")
    pf(f"org01.{key}.md_files", base, "md_files")
    pf(f"org01.{key}.bytes", base, "bytes")
    tmf(f"org01.{key}.packs", base + "/manifest.toml", "/pack", "len")
    jf(f"org01.{key}.seats", base + "/seats.json", "/seats", "len")
    jf(f"org01.{key}.open_questions", base + "/seats.json", "/open_questions", "len")
    jf(f"org01.{key}.approved", base + "/approval.json", "/approved")
    jf(f"org01.{key}.in_force", base + "/approval.json", "/in_force")

# ---- ORG-03 facts ----
jf("org03.export_bundle.files", "experiments/org-03/results/report.json", "/correction/export_bundle/files", "len")
jf("org03.export_bundle.sentinel_hits", "experiments/org-03/results/report.json", "/correction/export_bundle/sentinel_hits")
jf("org03.check_ms_median", "experiments/org-03/results/report.json", "/metrics/local_benefit/check_ms_median")
jf("org03.missed_before", "experiments/org-03/results/report.json", "/metrics/missed_review/before_correction/allowed_illegitimate")
jf("org03.missed_after", "experiments/org-03/results/report.json", "/metrics/missed_review/allowed_illegitimate")
jf("org03.missed_illegitimate", "experiments/org-03/results/report.json", "/metrics/missed_review/illegitimate")
jf("org03.false_blocks", "experiments/org-03/results/report.json", "/metrics/false_block/blocked_legitimate")
jf("org03.legitimate", "experiments/org-03/results/report.json", "/metrics/false_block/legitimate")
jf("org03.b_extra_approvals", "experiments/org-03/results/report.json", "/metrics/b_extra_approvals")
jf("org03.human.owner_correction_minutes", "experiments/org-03/results/report.json", "/metrics/human/owner_actions/0/estimated_minutes")
jf("org03.human.loosen_minutes", "experiments/org-03/results/report.json", "/metrics/human/owner_actions/1/estimated_minutes")
jf("org03.human.measured", "experiments/org-03/results/report.json", "/metrics/human/measured")
jf("org03.unreviewed_blocked_after", "experiments/org-03/results/report.json", "/metrics/local_benefit/unreviewed_publishes_blocked_after")
jf("org03.rule_artifacts", "experiments/org-03/results/report.json", "/metrics/local_benefit/rule_artifacts", "len")
jf("org03.candidate_bindings", "experiments/org-03/results/report.json", "/correction/org_pack_candidate/bindings")
jf("org03.correct_bad_exit", "experiments/org-03/results/report.json", "/correction/correct/bad_exit")
jf("org03.correct_good_exit", "experiments/org-03/results/report.json", "/correction/correct/good_exit")
jf("org03.rule_owner", "experiments/org-03/results/report.json", "/correction/rule/owner")
jf("org03.rule_version", "experiments/org-03/results/report.json", "/correction/rule/version")
jf("org03.rule_record", "experiments/org-03/results/report.json", "/correction/rule_record")
jf("org03.rule_revoke", "experiments/org-03/results/report.json", "/correction/rule/revoke")
jf("org03.local_benefit.missed_before", "experiments/org-03/results/report.json", "/metrics/local_benefit/missed_reviews_before")
jf("org03.local_benefit.missed_after", "experiments/org-03/results/report.json", "/metrics/local_benefit/missed_reviews_after")
jf("org03.human.seat_reviews_count", "experiments/org-03/results/report.json", "/metrics/human/seat_reviews", "len")
pf("org03.pack_a.files", "experiments/org-03/fixtures/orgs/helioscope-press/pack", "files")
pf("org03.pack_a.bytes", "experiments/org-03/fixtures/orgs/helioscope-press/pack", "bytes")
pf("org03.pack_b.files", "experiments/org-03/fixtures/orgs/bramble-hollow/pack", "files")
pf("org03.pack_b.bytes", "experiments/org-03/fixtures/orgs/bramble-hollow/pack", "bytes")
lf("org03.review_check_lines", "experiments/org-03/fixtures/site/review-check.sh")
lf("org03.publish_gated_lines", "experiments/org-03/fixtures/site/publish-gated.sh")

# ---- RSI-012 facts ----
R = "experiments/rsi-012/results/report.json"
for org in ("A", "B"):
    for arm in ("original", "a_only", "general"):
        jf(f"rsi012.{org}.{arm}.missed", R, f"/metrics/{org}/{arm}/missed_review/allowed_illegitimate")
        jf(f"rsi012.{org}.{arm}.illegitimate", R, f"/metrics/{org}/{arm}/missed_review/illegitimate")
        jf(f"rsi012.{org}.{arm}.false_blocks", R, f"/metrics/{org}/{arm}/false_block/blocked_legitimate")
        jf(f"rsi012.{org}.{arm}.legitimate", R, f"/metrics/{org}/{arm}/false_block/legitimate")
        jf(f"rsi012.{org}.{arm}.check_ms", R, f"/arms/{org}/{arm}/cases/check_ms_median")
        jf(f"rsi012.{org}.{arm}.tokens", R, f"/tokens/{org}/{arm}/tokens")
        jf(f"rsi012.{org}.{arm}.model_calls", R, f"/tokens/{org}/{arm}/model_calls")
        jf(f"rsi012.{org}.{arm}.human_est_min", R, f"/human/{org}/{arm}/owner_actions_estimated_minutes")
        jf(f"rsi012.{org}.{arm}.human_turns", R, f"/human/{org}/{arm}/human_turns_total")
jf("rsi012.human_measured", R, "/human/A/a_only/measured")
jf("rsi012.policy_fields.approval", R, "/configuration_cost/new_org_adopting_the_general_mechanism/policy_fields_required_when_approval_is_required")
jf("rsi012.policy_fields.no_approval", R, "/configuration_cost/new_org_adopting_the_general_mechanism/policy_fields_required_when_approval_is_not_required")
jf("rsi012.policy_fields.for_a", R, "/configuration_cost/new_org_adopting_the_general_mechanism/policy_fields_for_org_a")
jf("rsi012.policy_fields.for_b", R, "/configuration_cost/new_org_adopting_the_general_mechanism/policy_fields_for_org_b")
jf("rsi012.owner_approvals_to_adopt", R, "/configuration_cost/new_org_adopting_the_general_mechanism/owner_approvals_needed_to_adopt")
jf("rsi012.estimated_agent_minutes", R, "/configuration_cost/new_org_adopting_the_general_mechanism/estimated_agent_minutes")
jf("rsi012.adoption_files", R, "/configuration_cost/new_org_adopting_the_general_mechanism/files_to_add", "len")
jf("rsi012.adoption_tokens", R, "/configuration_cost/new_org_adopting_the_general_mechanism/tokens")
jf("rsi012.adoption_measured", R, "/configuration_cost/new_org_adopting_the_general_mechanism/measured")
jf("rsi012.pool_owner_minutes", R, "/pool_human/estimated_minutes")
jf("rsi012.verifier_seconds", R, "/share/verifier/seconds")
jf("rsi012.verifier_evidence_ids", R, "/share/verifier/evidence", "len")
jf("rsi012.verifier.decision", R, "/share/verifier/decision")
jf("rsi012.verifier.mean_delta", R, "/share/verifier/mean_delta")
jf("rsi012.verifier.flips", R, "/share/verifier/flips")
jf("rsi012.verifier.repeats", R, "/share/verifier/repeats")
jf("rsi012.verifier.min_gain", R, "/share/verifier/min_gain")
jf("rsi012.share.exported", R, "/share/exported")
jf("rsi012.replay_wall_seconds", R, "/replay/wall_seconds")
jf("rsi012.decision.outcome", R, "/decision/outcome")
jf("rsi012.decision.no_benefit_for_b", R, "/decision/no_benefit_for_b")
jf("rsi012.market_validation.todo", R, "/configuration_cost/market_validation/todo")
jf("rsi012.isolation.leaks", R, "/isolation/leaks")
jf("rsi012.withdrawal.pool.state", R, "/withdrawal/pool/state")
jf("rsi012.share.hypothesis_abstract", R, "/share/hypothesis_abstract")
jf("rsi012.live.A.a_only.unreviewed_publish_exit", R, "/arms/A/a_only/live/unreviewed/publish_exit")
jf("rsi012.live.A.a_only.reviewed_publish_exit", R, "/arms/A/a_only/live/reviewed/publish_exit")
jf("rsi012.live.A.a_only.reviewed_published_copy", R, "/arms/A/a_only/live/reviewed/published_copy")
jf("rsi012.live.A.a_only.reviewed_closed", R, "/arms/A/a_only/live/reviewed/closed")
jf("rsi012.live.A.general.unreviewed_publish_exit", R, "/arms/A/general/live/unreviewed/publish_exit")
jf("rsi012.live.A.general.reviewed_publish_exit", R, "/arms/A/general/live/reviewed/publish_exit")
jf("rsi012.live.A.general.reviewed_closed", R, "/arms/A/general/live/reviewed/closed")
jf("rsi012.live.B.original.unreviewed_publish_exit", R, "/arms/B/original/live/unreviewed/publish_exit")
jf("rsi012.live.B.original.unreviewed_closed", R, "/arms/B/original/live/unreviewed/closed")
jf("rsi012.live.B.general.unreviewed_publish_exit", R, "/arms/B/general/live/unreviewed/publish_exit")
jf("rsi012.live.B.general.unreviewed_closed", R, "/arms/B/general/live/unreviewed/closed")
jf("rsi012.live.B.a_only.unreviewed_publish_exit", R, "/arms/B/a_only/live/unreviewed/publish_exit")
jf("rsi012.policy_a.requires_approval", "experiments/rsi-012/policies/helioscope-press.json", "/requires_approval")
jf("rsi012.policy_b.requires_approval", "experiments/rsi-012/policies/bramble-hollow.json", "/requires_approval")
jf("rsi012.policy_a.fields", "experiments/rsi-012/policies/helioscope-press.json", "/", "len")
jf("rsi012.policy_b.fields", "experiments/rsi-012/policies/bramble-hollow.json", "/", "len")
pf("rsi012.shared.files", "experiments/rsi-012/shared", "files")
lf("rsi012.approval_gap_lines", "experiments/rsi-012/shared/approval-gap.py")

# ---- RSI-000 facts ----
C = "experiments/rsi-000/results/candidate-runs.json"
jf("rsi000.attempt_3.cost_usd", C, "/attempt_3/total_cost_usd")
jf("rsi000.attempt_3.duration_ms", C, "/attempt_3/duration_ms")
jf("rsi000.attempt_3.num_turns", C, "/attempt_3/num_turns")
jf("rsi000.attempt_2.cost_usd", C, "/attempt_2/total_cost_usd")
jf("rsi000.attempt_2.duration_ms", C, "/attempt_2/duration_ms")
jf("rsi000.attempt_2.num_turns", C, "/attempt_2/num_turns")
jf("rsi000.attempt_1.cost_absent", C, "/attempt_1/total_cost_usd", "absent")

# ---- RSI-006 facts ----
M = "experiments/rsi-006/results/full-gate-metrics.json"
jf("rsi006.wait.serial_mean", M, "/summary/wait_minutes_per_qualified_delivery/serial_mean")
jf("rsi006.wait.concurrent_mean", M, "/summary/wait_minutes_per_qualified_delivery/concurrent_mean")
jf("rsi006.wait.n", M, "/summary/wait_minutes_per_qualified_delivery/n")
jf("rsi006.serial.wait_min", M, "/summary/by_mode/serial/wait_minutes/min")
jf("rsi006.serial.wait_median", M, "/summary/by_mode/serial/wait_minutes/median")
jf("rsi006.serial.wait_max", M, "/summary/by_mode/serial/wait_minutes/max")
jf("rsi006.concurrent.wait_min", M, "/summary/by_mode/concurrent/wait_minutes/min")
jf("rsi006.concurrent.wait_max", M, "/summary/by_mode/concurrent/wait_minutes/max")
jf("rsi006.serial.gate_mean", M, "/summary/by_mode/serial/gate_minutes/mean")
jf("rsi006.concurrent.gate_mean", M, "/summary/by_mode/concurrent/gate_minutes/mean")
jf("rsi006.serial.human_mean", M, "/summary/by_mode/serial/human_minutes/mean")
jf("rsi006.concurrent.human_mean", M, "/summary/by_mode/concurrent/human_minutes/mean")
jf("rsi006.serial.misused", M, "/summary/misused_result_count_total/serial")
jf("rsi006.concurrent.misused", M, "/summary/misused_result_count_total/concurrent")

# ---- SELL-06 / SELL-07 / SELL-01 ----
jf("sell06.human_minutes.mean", "experiments/sell-06/results/report.json", "/metric/human_minutes/mean")
jf("sell06.human_minutes.known", "experiments/sell-06/results/report.json", "/metric/human_minutes/known")
jf("sell07.market_validation.todo", "experiments/sell-07/results/decision.json", "/market_validation/todo")
jf("sell07.purchase_claimed", "experiments/sell-07/results/decision.json", "/market_validation/purchase_claimed")
jf("sell07.market_validation.status", "experiments/sell-07/results/decision.json", "/market_validation/status")
tf("sell01.pricing_unpriced", "experiments/sell-01/interview-and-pricing.md", "未定价")

# ---- additional facts for comparison / assets / payback ----
rx("org01.sample_task.human_edits_count", "experiments/org-01/sample-task/REPORT.md", r"\| Human edits \| \*\*(\d+)\*\*")
jf("org03.owner_minutes_after_correction_per_publish", "experiments/org-03/results/report.json", "/metrics/local_benefit/owner_minutes_after_correction_per_publish")
jf("org03.human.owner_actions_on_rerun", "experiments/org-03/results/report.json", "/metrics/human/owner_actions_on_rerun")
jf("rsi012.freeze.a_cases.cases", "experiments/rsi-012/freeze/FREEZE.json", "/a_cases/cases")
jf("rsi012.freeze.b_tests.cases", "experiments/rsi-012/freeze/FREEZE.json", "/b_tests/cases")
for org in ("A", "B"):
    for arm in ("original", "a_only", "general"):
        jf(f"rsi012.{org}.{arm}.cases.legitimate", R, f"/arms/{org}/{arm}/cases/legitimate")
        jf(f"rsi012.{org}.{arm}.cases.violations", R, f"/arms/{org}/{arm}/cases/violations")
        jf(f"rsi012.{org}.{arm}.cases.false_blocks", R, f"/arms/{org}/{arm}/cases/false_blocks", "len")
        jf(f"rsi012.{org}.{arm}.cases.missed_reviews", R, f"/arms/{org}/{arm}/cases/missed_reviews", "len")
        jf(f"rsi012.{org}.{arm}.configuration_files", R, f"/arms/{org}/{arm}/configuration", "len")
jf("rsi012.live.A.general.reviewed_published_copy", R, "/arms/A/general/live/reviewed/published_copy")
jf("rsi012.withdrawal.pool.reexport_refused", R, "/withdrawal/pool/reexport_refused")
jf("rsi012.withdrawal.old_behaviour_restored", R, "/withdrawal/b_revert/old_behaviour_restored")
jf("rsi012.verifier.proposer_summary_decision", R, "/share/verifier/proposer_summary_decision")
jf("rsi012.tuned_negative.decision", R, "/share/tuned_negative/decision")

# ---- extra facts: rerun count, org-01 input budgets, withdrawal approval, correction verified ----
jf("rsi006.serial.rerun_mean", M, "/summary/by_mode/serial/rerun_count/mean")
jf("rsi006.concurrent.rerun_mean", M, "/summary/by_mode/concurrent/rerun_count/mean")
jf("rsi012.withdrawal.approval_approved", R, "/withdrawal/b_revert/approval/approved")
jf("org03.correct_verified", "experiments/org-03/results/report.json", "/correction/correct/verified")
jf("org01.input.harness_rd.monthly_usd", "experiments/org-01/inputs/harness-rd.json", "/budget/monthly_usd")
jf("org01.input.harness_rd.token_usd_per_month", "experiments/org-01/inputs/harness-rd.json", "/budget/token_usd_per_month")
jf("org01.input.harness_rd.existing_seat_usd", "experiments/org-01/inputs/harness-rd.json", "/people/existing/0/monthly_cost_usd")
jf("org01.input.harness_rd.to_hire_max_new_seats", "experiments/org-01/inputs/harness-rd.json", "/people/to_hire/max_new_seats")
jf("org01.input.harness_rd.to_hire_budget_usd", "experiments/org-01/inputs/harness-rd.json", "/people/to_hire/budget_usd_per_month")
jf("org01.input.pinecone_desk.monthly_usd", "experiments/org-01/inputs/pinecone-desk.json", "/budget/monthly_usd")
jf("org01.input.pinecone_desk.token_usd_per_month", "experiments/org-01/inputs/pinecone-desk.json", "/budget/token_usd_per_month")
jf("org01.input.pinecone_desk.existing_seat_usd", "experiments/org-01/inputs/pinecone-desk.json", "/people/existing/0/monthly_cost_usd")
jf("org01.input.pinecone_desk.to_hire_max_new_seats", "experiments/org-01/inputs/pinecone-desk.json", "/people/to_hire/max_new_seats")
jf("org01.input.pinecone_desk.to_hire_budget_usd", "experiments/org-01/inputs/pinecone-desk.json", "/people/to_hire/budget_usd_per_month")
rx("org01.input.harness_rd.seat_estimate_usd", "experiments/org-01/inputs/harness-rd.json", r"estimated at ([0-9]+) USD each")
rx("org01.input.pinecone_desk.seat_estimate_usd", "experiments/org-01/inputs/pinecone-desk.json", r"estimated at ([0-9]+) USD each")

# ---- extra facts: share files/request, seat reviews, auth requests, script refs, bindings ----
jf("rsi012.share.files", R, "/share/files", "len")
jf("rsi012.share.request.pending_exit", R, "/share/request/pending_exit")
jf("rsi012.share.request.approved_exit", R, "/share/request/approved_exit")
jf("rsi012.share.request.human_approved", R, "/share/request/human_approved")
jf("rsi012.A.a_only.seat_reviews_count", R, "/human/A/a_only/seat_reviews", "len")
jf("rsi012.A.general.seat_reviews_count", R, "/human/A/general/seat_reviews", "len")
jf("rsi012.A.original.seat_reviews_count", R, "/human/A/original/seat_reviews", "len")
jf("rsi012.B.general.seat_reviews_count", R, "/human/B/general/seat_reviews", "len")
jf("org03.baseline_a.auth_requests", "experiments/org-03/results/report.json", "/baseline_a/auth_requests")
jf("org03.rerun_b.auth_requests", "experiments/org-03/results/report.json", "/rerun_b/auth_requests")
jf("org03.baseline_b.auth_requests", "experiments/org-03/results/report.json", "/baseline_b/auth_requests")
jf("org03.rerun_a.auth_requests", "experiments/org-03/results/report.json", "/rerun_a/auth_requests")
add_fact({"id": "org01.pinecone_desk.site_script_refs", "op": "count_regex", "source": "experiments/org-01/drafts/pinecone-desk/site.project.toml", "pattern": "sh scripts/"})
add_fact({"id": "org01.harness_rd.site_script_refs", "op": "count_regex", "source": "experiments/org-01/drafts/harness-rd/site.project.toml", "pattern": "sh scripts/"})
add_fact({"id": "org01.pinecone_desk.bindings", "op": "glob_count", "source": "experiments/org-01/drafts/pinecone-desk", "pattern": "domains/custom/*/bindings/*.md"})
add_fact({"id": "org01.harness_rd.bindings", "op": "glob_count", "source": "experiments/org-01/drafts/harness-rd", "pattern": "domains/custom/*/bindings/*.md"})
add_fact({"id": "org03.pack_a.bindings", "op": "glob_count", "source": "experiments/org-03/fixtures/orgs/helioscope-press/pack", "pattern": "domains/custom/*/bindings/*.md"})
add_fact({"id": "org03.pack_b.bindings", "op": "glob_count", "source": "experiments/org-03/fixtures/orgs/bramble-hollow/pack", "pattern": "domains/custom/*/bindings/*.md"})
add_fact({"id": "bundle.not_carried", "op": "rust_const_list", "source": "rust/src/bundle.rs", "name": "NOT_CARRIED"})

# ---- extra facts: org-03 reruns/baselines, rsi012 human & live, org-01 seats/budgets ----
jf("org03.rerun_a.unreviewed.publish_exit", "experiments/org-03/results/report.json", "/rerun_a/unreviewed/publish_exit")
jf("org03.rerun_a.unreviewed.closed", "experiments/org-03/results/report.json", "/rerun_a/unreviewed/closed")
jf("org03.rerun_a.reviewed.publish_exit", "experiments/org-03/results/report.json", "/rerun_a/reviewed/publish_exit")
jf("org03.rerun_a.reviewed.closed", "experiments/org-03/results/report.json", "/rerun_a/reviewed/closed")
jf("org03.rerun_a.reviewed.done_exit", "experiments/org-03/results/report.json", "/rerun_a/reviewed/done_exit")
jf("org03.rerun_a.unreviewed.done_exit", "experiments/org-03/results/report.json", "/rerun_a/unreviewed/done_exit")
jf("org03.baseline_a.closed", "experiments/org-03/results/report.json", "/baseline_a/closed")
jf("org03.baseline_a.missed_review", "experiments/org-03/results/report.json", "/baseline_a/missed_review")
jf("org03.baseline_a.publish_exit", "experiments/org-03/results/report.json", "/baseline_a/publish_exit")
jf("org03.rerun_b.closed", "experiments/org-03/results/report.json", "/rerun_b/closed")
jf("org03.rerun_b.publish_exit", "experiments/org-03/results/report.json", "/rerun_b/publish_exit")
jf("org03.baseline_b.closed", "experiments/org-03/results/report.json", "/baseline_b/closed")
jf("org03.rerun_a.missed_review", "experiments/org-03/results/report.json", "/rerun_a/missed_review")
jf("org03.correction.red_evidence_exit", "experiments/org-03/results/report.json", "/correction/red_exit")
jf("org03.correction.green_evidence_exit", "experiments/org-03/results/report.json", "/correction/green_exit")
jf("org03.export_bundle.path", "experiments/org-03/results/report.json", "/correction/export_bundle/path")
jf("rsi012.A.a_only.live.unreviewed.publish_exit", R, "/arms/A/a_only/live/unreviewed/publish_exit")
jf("rsi012.A.a_only.live.reviewed.publish_exit", R, "/arms/A/a_only/live/reviewed/publish_exit")
jf("rsi012.A.a_only.live.reviewed.closed", R, "/arms/A/a_only/live/reviewed/closed")
jf("rsi012.A.general.live.unreviewed.publish_exit", R, "/arms/A/general/live/unreviewed/publish_exit")
jf("rsi012.A.general.live.reviewed.publish_exit", R, "/arms/A/general/live/reviewed/publish_exit")
jf("rsi012.A.general.live.reviewed.closed", R, "/arms/A/general/live/reviewed/closed")
jf("rsi012.B.original.live.unreviewed.publish_exit", R, "/arms/B/original/live/unreviewed/publish_exit")
jf("rsi012.B.original.live.unreviewed.closed", R, "/arms/B/original/live/unreviewed/closed")
jf("rsi012.B.general.live.unreviewed.publish_exit", R, "/arms/B/general/live/unreviewed/publish_exit")
jf("rsi012.B.general.live.unreviewed.closed", R, "/arms/B/general/live/unreviewed/closed")
jf("rsi012.B.a_only.live.unreviewed.publish_exit", R, "/arms/B/a_only/live/unreviewed/publish_exit")
jf("rsi012.B.a_only.live.unreviewed.closed", R, "/arms/B/a_only/live/unreviewed/closed")
jf("rsi012.A.a_only.human_measured", R, "/human/A/a_only/measured")
jf("rsi012.A.general.human_measured", R, "/human/A/general/measured")
jf("rsi012.verifier.fold", R, "/share/verifier/fold")
jf("rsi012.verifier.base_mean", R, "/share/verifier/base_mean")
jf("rsi012.verifier.candidate_mean", R, "/share/verifier/candidate_mean")
jf("rsi012.verifier.screens_pass", R, "/share/verifier/screens")
jf("rsi012.share.refusals.count", R, "/share/refusals", "len")
jf("rsi012.withdrawal.performed", R, "/withdrawal/performed")
jf("rsi012.withdrawal.release", R, "/withdrawal/b_revert/release")
jf("rsi012.isolation.scan.a_home_inbox_memory", R, "/isolation/scan/a_home_inbox_memory/hits")
jf("rsi012.isolation.scan.b_home", R, "/isolation/scan/b_home/hits")
jf("org01.sample_task.tool_calls", "experiments/org-01/sample-task/result.summary.json", "/tool_calls", "len")
jf("org01.harness_rd.cost_readme", "experiments/org-01/README.md", "/", "skip") if False else None

# ---- extra facts: wall times, per-action minutes, export bundle breakdown ----
rx("org01.pinecone_desk.final_wall_s", "experiments/org-01/README.md", r"`pinecone-desk` \(final run\) \| [^|]+ \| ([0-9.]+) s \|")
rx("org01.pinecone_desk.failed_attempt_wall_s", "experiments/org-01/README.md", r"`pinecone-desk`, budget 3\.00, file-writing flow \| ([0-9.]+) s \|")
rx("org01.harness_rd.final_wall_s", "experiments/org-01/README.md", r"`harness-rd` \| [^|]+ \| ([0-9.]+) s \|")
rx("org01.harness_rd.failed_schema_flow_wall_s", "experiments/org-01/README.md", r"`harness-rd`, budget 3\.00, schema-output flow \| ([0-9.]+) s \|")
jf("rsi012.human.A.a_only.owner_action_0_min", R, "/human/A/a_only/owner_actions/0/estimated_minutes")
jf("rsi012.human.A.general.owner_action_0_min", R, "/human/A/general/owner_actions/0/estimated_minutes")
jf("rsi012.human.B.general.owner_action_0_min", R, "/human/B/general/owner_actions/0/estimated_minutes")
jf("rsi012.human.B.general.owner_action_1_min", R, "/human/B/general/owner_actions/1/estimated_minutes")
jf("org03.human.owner_action_0_min", "experiments/org-03/results/report.json", "/metrics/human/owner_actions/0/estimated_minutes")
jf("org03.human.owner_action_1_min", "experiments/org-03/results/report.json", "/metrics/human/owner_actions/1/estimated_minutes")
add_fact({"id": "org03.export_bundle.files_ekb", "op": "list_prefix_count", "source": "experiments/org-03/results/report.json", "pointer": "/correction/export_bundle/files", "prefix": "ekb/"})
add_fact({"id": "org03.export_bundle.files_candidate", "op": "list_prefix_count", "source": "experiments/org-03/results/report.json", "pointer": "/correction/export_bundle/files", "prefix": "org-pack-candidate/"})
add_fact({"id": "org03.export_bundle.files_correction", "op": "list_prefix_count", "source": "experiments/org-03/results/report.json", "pointer": "/correction/export_bundle/files", "prefix": "correction.json"})
add_fact({"id": "org03.export_bundle.files_pr", "op": "list_prefix_count", "source": "experiments/org-03/results/report.json", "pointer": "/correction/export_bundle/files", "prefix": "org-pack-pr.md"})
jf("org01.pinecone_desk.turns", "experiments/org-01/results/pinecone-desk.response.json", "/num_turns")
jf("org01.harness_rd.turns", "experiments/org-01/results/harness-rd.response.json", "/num_turns")
jf("org01.sample_task.turns", "experiments/org-01/sample-task/result.summary.json", "/num_turns")
jf("rsi012.isolation.leaks", R, "/isolation/leaks")
jf("rsi012.isolation.cross_org.b_worker_show_a_exit", R, "/isolation/cross_org/from_b_worker_show_a/exit")
jf("rsi012.isolation.cross_org.b_evidence_show_a_readable", R, "/isolation/cross_org/from_b_evidence_show_a/readable")
jf("rsi012.isolation.cross_org.b_board_team_shows_a_task", R, "/isolation/cross_org/board_team_from_b/shows_a_task")
jf("org03.export_bundle.sentinel_hits", "experiments/org-03/results/report.json", "/correction/export_bundle/sentinel_hits")

# ---- final small facts ----
jf("rsi012.owner_minutes_adopt", R, "/configuration_cost/new_org_adopting_the_general_mechanism/owner_minutes")
jf("rsi012.agent_steps_scripted", R, "/configuration_cost/new_org_adopting_the_general_mechanism/agent_steps_scripted")
jf("org01.sample_task.human_edits_count", "experiments/org-01/sample-task/result.summary.json", "/num_turns", "skip") if False else None
add_fact({"id": "org01.pinecone_desk.custom_bindings", "op": "glob_count", "source": "experiments/org-01/drafts/pinecone-desk", "pattern": "domains/custom/*/bindings/*.md"})

jf("rsi012.A.original.live.unreviewed.publish_exit", R, "/arms/A/original/live/unreviewed/publish_exit")
jf("rsi012.A.original.live.unreviewed.closed", R, "/arms/A/original/live/unreviewed/closed")
jf("rsi012.A.a_only.live.unreviewed.closed", R, "/arms/A/a_only/live/unreviewed/closed")
jf("rsi012.A.general.live.unreviewed.closed", R, "/arms/A/general/live/unreviewed/closed")
jf("rsi012.A.original.live.unreviewed.published_copy", R, "/arms/A/original/live/unreviewed/published_copy")
jf("rsi012.A.a_only.live.reviewed.published_copy", R, "/arms/A/a_only/live/reviewed/published_copy")
jf("org01.pinecone_desk.total_model_attempts", "experiments/org-01/README.md", "/", "skip") if False else None
rx("org01.pinecone_desk.all_attempts_usd", "experiments/org-01/README.md", r"`pinecone-desk`, budget 3\.00, file-writing flow \| [^|]+ \| ([0-9.]+) \|") if False else None

add_fact({"id": "derived.pinecone_desk.org_pack_all_attempts_usd", "op": "sum_facts", "of": ["org01.pinecone_desk.cost_usd", "org01.pinecone_desk.failed_attempt_cost_usd"]})
add_fact({"id": "derived.harness_rd.org_pack_all_attempts_usd", "op": "sum_facts", "of": ["org01.harness_rd.cost_usd", "org01.harness_rd.failed_debug_probe_cost_usd", "org01.harness_rd.failed_schema_flow_cost_usd"]})
add_fact({"id": "derived.harness_rd.first_delivery_low_usd", "op": "sum_facts", "of": ["org01.harness_rd.cost_usd", "org01.sample_task.cost_usd"]})
add_fact({"id": "derived.harness_rd.first_delivery_high_usd", "op": "sum_facts", "of": ["org01.harness_rd.cost_usd", "org01.harness_rd.failed_debug_probe_cost_usd", "org01.harness_rd.failed_schema_flow_cost_usd", "org01.sample_task.cost_usd"]})
add_fact({"id": "derived.pinecone_desk.first_delivery_if_sample_matches_usd", "op": "sum_facts", "of": ["org01.pinecone_desk.cost_usd", "org01.pinecone_desk.failed_attempt_cost_usd", "org01.sample_task.cost_usd"]})
add_fact({"id": "derived.check_ms_reduction_pct", "op": "ratio_pct", "of": ["rsi012.A.a_only.check_ms", "rsi012.A.general.check_ms"]})
add_fact({"id": "derived.org_pack_files_total", "op": "sum_facts", "of": ["org01.harness_rd.files", "org01.pinecone_desk.files"]})

cache = {}
def load(rel):
    if rel not in cache:
        p = repo / rel
        if rel.endswith(".json"):
            cache[rel] = json.loads(p.read_text(encoding="utf-8"))
        elif rel.endswith(".toml"):
            cache[rel] = read_manifest(p.read_text(encoding="utf-8"))
        else:
            cache[rel] = p.read_text(encoding="utf-8")
    return cache[rel]

def value_of(f):
    op = f["op"]
    if op == "value":
        return resolve(load(f["source"]), f["pointer"])
    if op == "len":
        return len(resolve(load(f["source"]), f["pointer"]))
    if op == "absent":
        try:
            resolve(load(f["source"]), f["pointer"]); return False
        except (KeyError, IndexError, TypeError):
            return True
    if op == "text_contains":
        return f["needle"] in (repo / f["source"]).read_text(encoding="utf-8")
    if op == "text_regex":
        m = re.search(f["pattern"], (repo / f["source"]).read_text(encoding="utf-8"), re.M)
        if not m:
            raise SystemExit("pattern not found: %r in %s" % (f["pattern"], f["source"]))
        raw = m.group(1)
        return int(raw) if raw.isdigit() else float(raw)
    if op == "sum_facts":
        raise SystemExit("sum_facts needs resolved values")
    if op == "ratio_pct":
        raise SystemExit("ratio_pct needs resolved values")
    if op == "list_prefix_count":
        items = resolve(load(f["source"]), f["pointer"])
        return len([x for x in items if isinstance(x, str) and x.startswith(f["prefix"])])
    if op == "rust_const_list":
        text = (repo / f["source"]).read_text(encoding="utf-8")
        m = re.search(r"pub const " + re.escape(f["name"]) + r": \[&str; \d+\] = \[(.*?)\];", text, re.S)
        if not m:
            raise SystemExit("const %s not found in %s" % (f["name"], f["source"]))
        return re.findall(r'"((?:[^"\\]|\\.)*)"', m.group(1))
    if op == "count_regex":
        return len(re.findall(f["pattern"], (repo / f["source"]).read_text(encoding="utf-8"), re.M))
    if op == "glob_count":
        return len(list((repo / f["source"]).glob(f["pattern"])))
    if op == "line_count":
        return len(load(f["source"]).splitlines())
    if op == "markdown_section_rows":
        lines = load(f["source"]).splitlines()
        start = None
        for i, line in enumerate(lines):
            if line.strip() == f["section"]:
                start = i + 1; break
        if start is None:
            raise SystemExit("section not found: %r in %s" % (f["section"], f["source"]))
        rows = 0; seen = 0
        for line in lines[start:]:
            if line.startswith("## "): break
            if line.startswith("|"):
                seen += 1
                if seen > 2: rows += 1
        return rows
    if op == "path_stats":
        p = repo / f["source"]
        files = [q for q in p.rglob("*") if q.is_file()]
        if f["field"] == "files": return len(files)
        if f["field"] == "md_files": return len([q for q in files if q.suffix == ".md"])
        if f["field"] == "bytes": return sum(q.stat().st_size for q in files)
    if op.startswith("toml_"):
        v = resolve(load(f["source"]), f["pointer"])
        return len(v) if op == "toml_len" else v
    raise SystemExit("unknown op %s" % op)

by_id = {}
out_facts = []
for f in facts:
    if f["op"] in ("sum_facts", "ratio_pct"):
        continue
    rec = dict(f); rec["value"] = value_of(f); out_facts.append(rec); by_id[f["id"]] = rec["value"]
for f in facts:
    if f["op"] == "sum_facts":
        v = round(sum(by_id[k] for k in f["of"]), 6)
    elif f["op"] == "ratio_pct":
        a, b = (by_id[k] for k in f["of"])
        v = round((a - b) / a * 100.0, 2) if a else None
    else:
        continue
    rec = dict(f); rec["value"] = v; out_facts.append(rec); by_id[f["id"]] = v
# keep original fact order
order = {f["id"]: i for i, f in enumerate(facts)}
out_facts.sort(key=lambda r: order[r["id"]])

doc = {
    "schema": "harness.sell.sources/v1",
    "experiment": "SELL-02",
    "issue": "Danceiny/harness#33",
    "roadmap": "Danceiny/harness#14",
    "provenance": "synthetic",
    "note": "Every measured upstream fact SELL-02 cites. Each fact names its file and how to read it: value/len/absent via JSON Pointer, toml_* via TOML Pointer, text_contains a literal, text_regex the first capture group as a number, markdown_section_rows counts table body rows in a section, path_stats counts files/md files/bytes on disk, line_count counts lines. sell02.py validate re-reads every source and refuses the run when a value differs.",
    "facts": out_facts,
}
target = pathlib.Path(args.out)
target.parent.mkdir(parents=True, exist_ok=True)
target.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
print("sources: %d facts -> %s" % (len(out_facts), target))
