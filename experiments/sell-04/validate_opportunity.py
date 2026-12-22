#!/usr/bin/env python3
"""Validate a Seller opportunity record (schema harness.sell.opportunity/v1).

Minimal, stdlib-only validator for the Seller workflow sample (issue #35, SELL-04).
It checks the required fields of one opportunity record and the workflow rules:

  * a missing problem source sends the record back to investigation;
  * an effect claim, or a passed validation, without recorded evidence is blocked;
  * without an owner's authorization the record stays in draft: no trial, no
    user/paid validation and no effect claim may be recorded yet;
  * technical pass, user validation and paid validation are recorded separately
    and each needs its own kind of evidence (a simulated trial never counts as
    user validation);
  * an internal refactor may skip the market steps (user and paid validation are
    not_applicable); an external opportunity may not;
  * a measurement marked pending is a placeholder: every metric is null and a
    note says why, so missing data (待 #18 实测) is never read as a result; a
    metric marked recorded needs a numeric value and recorded evidence, and a
    missing value or evidence is refused as evidence_required.

Usage:
    python3 validate_opportunity.py <opportunity.json>

Prints one JSON report on stdout. Exit 0 when the record is valid (ready to
advance, or a valid draft awaiting authorization); 1 when a rule refuses it;
2 when the file cannot be read or is not JSON. Python 3 standard library only.
"""

import argparse
import json
import re
import sys

SCHEMA = "harness.sell.opportunity/v1"
REPORT_SCHEMA = "harness.sell.validation/v1"
OPPORTUNITY_ID = re.compile(r"^[a-z0-9][a-z0-9-]{2,63}$")
EVIDENCE_ID = re.compile(r"^E-[0-9]{8}-[0-9a-f]{6}$")

KINDS = ("external", "internal_refactor")
SOURCE_TYPES = ("issue", "interview", "public_feedback", "ticket", "observation")
EVIDENCE_KINDS = (
    "measurement",
    "demo",
    "trial_simulated",
    "trial_real",
    "user_validation",
    "payment",
)
EVIDENCE_STATUSES = ("recorded", "planned")
AUTH_STATUSES = ("not_requested", "pending", "granted", "denied")
TRIAL_MODES = ("none", "simulated", "real")
TRIAL_STATUSES = ("not_started", "completed", "failed")
CLAIM_KINDS = ("effect", "internal")
VALIDATION_STATUSES = ("not_started", "passed", "failed", "not_applicable")
DECISION_STATUSES = ("pending", "continue", "change", "stop")
TECHNICAL_KINDS = ("measurement", "demo", "trial_simulated", "trial_real")
EFFECT_KINDS = (
    "measurement",
    "demo",
    "trial_simulated",
    "trial_real",
    "user_validation",
)
MARKET_STEPS = ("user", "paid")
STEPS = ("technical", "user", "paid")
MEASUREMENT_METRICS = ("wait_minutes", "rerun_count", "human_minutes", "misused_result_count")
MEASUREMENT_STATUSES = ("recorded", "pending")


def nonempty(value):
    return isinstance(value, str) and value.strip() != ""


def number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


class Checker:
    def __init__(self):
        self.rules = []

    def check(self, rule, ok, detail=""):
        self.rules.append({"rule": rule, "ok": bool(ok), "detail": detail})
        return bool(ok)

    def failed(self):
        return [r["rule"] for r in self.rules if not r["ok"]]


def dict_of(value):
    return value if isinstance(value, dict) else {}


def list_of(value):
    return value if isinstance(value, list) else []


def validate(doc):
    c = Checker()
    if not isinstance(doc, dict):
        c.check("schema", False, "the record is not a JSON object")
        return build_report(None, c, "invalid")
    c.check(
        "schema",
        doc.get("schema") == SCHEMA,
        "schema is %r, want %r" % (doc.get("schema"), SCHEMA),
    )
    oid = doc.get("opportunity_id")
    c.check(
        "opportunity_id",
        isinstance(oid, str) and bool(OPPORTUNITY_ID.match(oid)),
        "opportunity_id must match %s" % OPPORTUNITY_ID.pattern,
    )
    kind = doc.get("kind")
    c.check("kind", kind in KINDS, "kind must be one of %s" % (KINDS,))
    c.check("title", nonempty(doc.get("title")), "title is required")

    audience = dict_of(doc.get("audience"))
    for key in ("segment", "users", "budget_decider"):
        c.check(
            "audience." + key,
            nonempty(audience.get(key)),
            "audience.%s is required" % key,
        )

    problem = dict_of(doc.get("problem"))
    sources = problem.get("source")
    valid_sources = []
    if isinstance(sources, list):
        valid_sources = [
            s
            for s in sources
            if isinstance(s, dict)
            and s.get("type") in SOURCE_TYPES
            and nonempty(s.get("ref"))
        ]
    has_source = bool(valid_sources) and isinstance(sources, list) and len(valid_sources) == len(sources)
    c.check(
        "problem.source",
        has_source,
        "a problem needs at least one source (issue, interview, public_feedback, ticket, observation) with a ref",
    )
    c.check("problem.statement", nonempty(problem.get("statement")), "problem.statement is required")
    c.check(
        "problem.cost_hypothesis",
        nonempty(problem.get("cost_hypothesis")),
        "problem.cost_hypothesis is required",
    )

    hypothesis = dict_of(doc.get("hypothesis"))
    for key in ("statement", "falsifier", "measure"):
        c.check(
            "hypothesis." + key,
            nonempty(hypothesis.get(key)),
            "hypothesis.%s is required" % key,
        )

    owner = dict_of(doc.get("owner"))
    c.check("owner.accountable", nonempty(owner.get("accountable")), "owner.accountable is required")
    c.check("owner.role", nonempty(owner.get("role")), "owner.role is required")

    budget = dict_of(doc.get("budget"))
    c.check("budget.unit", nonempty(budget.get("unit")), "budget.unit is required")
    c.check("budget.amount", number(budget.get("amount")) and budget.get("amount") >= 0, "budget.amount >= 0")
    c.check("budget.spent", number(budget.get("spent")) and budget.get("spent") >= 0, "budget.spent >= 0")

    experiment = dict_of(doc.get("experiment"))
    c.check("experiment.id", nonempty(experiment.get("id")), "experiment.id is required")
    c.check(
        "experiment.evidence_ids",
        isinstance(experiment.get("evidence_ids"), list),
        "experiment.evidence_ids must be a list",
    )

    tasks = doc.get("tasks")
    c.check("tasks", isinstance(tasks, list) and len(tasks) > 0, "tasks must list at least one task")
    seen_tasks = set()
    for index, task in enumerate(list_of(tasks)):
        if not isinstance(task, dict):
            c.check("task", False, "tasks[%d] is not an object" % index)
            continue
        c.check("task.step", nonempty(task.get("step")), "tasks[%d].step is required" % index)
        c.check("task.title", nonempty(task.get("title")), "tasks[%d].title is required" % index)
        task_id = task.get("task_id")
        c.check("task.task_id", nonempty(task_id), "tasks[%d].task_id is required" % index)
        c.check(
            "task.state",
            task.get("state") in ("open", "queued", "active", "done"),
            "tasks[%d].state must be open, queued, active or done" % index,
        )
        if nonempty(task_id):
            c.check(
                "duplicate_task",
                task_id not in seen_tasks,
                "task %s is listed twice" % task_id,
            )
            seen_tasks.add(task_id)

    evidence = doc.get("evidence")
    c.check("evidence", isinstance(evidence, list), "evidence must be a list")
    recorded = {}
    seen_evidence = set()
    for index, entry in enumerate(list_of(evidence)):
        if not isinstance(entry, dict):
            c.check("evidence_entry", False, "evidence[%d] is not an object" % index)
            continue
        eid = entry.get("id")
        c.check(
            "evidence.id",
            isinstance(eid, str) and bool(EVIDENCE_ID.match(eid)),
            "evidence[%d].id must match %s" % (index, EVIDENCE_ID.pattern),
        )
        c.check(
            "evidence.kind",
            entry.get("kind") in EVIDENCE_KINDS,
            "evidence[%d].kind must be one of %s" % (index, EVIDENCE_KINDS),
        )
        c.check("evidence.claim", nonempty(entry.get("claim")), "evidence[%d].claim is required" % index)
        c.check(
            "evidence.status",
            entry.get("status") in EVIDENCE_STATUSES,
            "evidence[%d].status must be recorded or planned" % index,
        )
        if isinstance(eid, str):
            c.check(
                "duplicate_evidence",
                eid not in seen_evidence,
                "evidence %s is listed twice" % eid,
            )
            seen_evidence.add(eid)
            if entry.get("status") == "recorded" and entry.get("kind") in EVIDENCE_KINDS:
                recorded[eid] = entry

    def recorded_kinds(ids):
        return [recorded[i]["kind"] for i in ids if i in recorded]

    def missing_ids(ids):
        return [i for i in ids if i not in recorded]

    authorization = dict_of(doc.get("authorization"))
    auth_status = authorization.get("status")
    c.check("authorization.status", auth_status in AUTH_STATUSES, "authorization.status is required")
    granted = auth_status == "granted"
    if granted:
        c.check(
            "authorization.ref",
            nonempty(authorization.get("ref")),
            "a granted authorization names the message or grant it came from",
        )

    validations = dict_of(doc.get("validations"))
    validation_summary = {}
    for step in STEPS:
        entry = validations.get(step)
        if not isinstance(entry, dict):
            c.check("validations." + step, False, "validations.%s is recorded separately: {status, evidence_ids}" % step)
            validation_summary[step] = "missing"
            continue
        status = entry.get("status")
        validation_summary[step] = status
        c.check(
            "validations.%s.status" % step,
            status in VALIDATION_STATUSES,
            "validations.%s.status must be one of %s" % (step, VALIDATION_STATUSES),
        )
        ids = entry.get("evidence_ids")
        ids = ids if isinstance(ids, list) else []
        if status == "passed":
            missing = missing_ids(ids)
            kinds = recorded_kinds(ids)
            c.check(
                "validations.%s.evidence" % step,
                bool(ids) and not missing,
                "validations.%s passed needs recorded evidence; missing or planned: %s"
                % (step, ", ".join(missing) if missing else ("none cited" if not ids else "ok")),
            )
            if step == "technical":
                c.check(
                    "validations.technical.evidence",
                    any(k in TECHNICAL_KINDS for k in kinds),
                    "technical pass needs measurement, demo or trial evidence",
                )
            elif step == "user":
                c.check(
                    "simulated_trial_is_not_user_validation",
                    not ("trial_simulated" in kinds and "user_validation" not in kinds and "trial_real" not in kinds),
                    "a simulated trial never counts as user validation: record user_validation or trial_real",
                )
                c.check(
                    "validations.user.evidence",
                    any(k in ("user_validation", "trial_real") for k in kinds),
                    "user validation passed needs recorded user_validation or trial_real evidence",
                )
            elif step == "paid":
                c.check(
                    "validations.paid.evidence",
                    "payment" in kinds,
                    "paid validation passed needs recorded payment evidence",
                )
        if kind == "external" and status == "not_applicable":
            c.check(
                "external_cannot_skip_market",
                False,
                "validations.%s is not_applicable only for an internal_refactor" % step,
            )
        if kind == "internal_refactor" and step in MARKET_STEPS and status in ("not_applicable", "not_started"):
            c.check(
                "internal_refactor_market_steps",
                True,
                "market step %s skipped for an internal refactor" % step,
            )

    trial = dict_of(doc.get("trial"))
    mode = trial.get("mode")
    trial_status = trial.get("status")
    c.check("trial.mode", mode in TRIAL_MODES, "trial.mode must be one of %s" % (TRIAL_MODES,))
    c.check("trial.status", trial_status in TRIAL_STATUSES, "trial.status must be one of %s" % (TRIAL_STATUSES,))
    trial_ids = trial.get("evidence_ids") if isinstance(trial.get("evidence_ids"), list) else []
    if trial_status == "completed":
        want = "trial_simulated" if mode == "simulated" else "trial_real"
        missing = missing_ids(trial_ids)
        kinds = recorded_kinds(trial_ids)
        c.check(
            "trial_without_evidence",
            mode != "none" and bool(trial_ids) and not missing and all(k == want for k in kinds),
            "a completed trial needs recorded %s evidence (simulated results listed separately)" % want,
        )

    claims = doc.get("claims")
    c.check("claims", isinstance(claims, list), "claims must be a list (may be empty)")
    has_effect_claim = False
    for index, claim in enumerate(list_of(claims)):
        if not isinstance(claim, dict):
            c.check("claim", False, "claims[%d] is not an object" % index)
            continue
        ck = claim.get("kind")
        c.check("claim.kind", ck in CLAIM_KINDS, "claims[%d].kind must be effect or internal" % index)
        c.check("claim.statement", nonempty(claim.get("statement")), "claims[%d].statement is required" % index)
        ids = claim.get("evidence_ids") if isinstance(claim.get("evidence_ids"), list) else []
        if ck == "effect":
            has_effect_claim = True
            missing = missing_ids(ids)
            kinds = recorded_kinds(ids)
            c.check(
                "effect_without_evidence",
                bool(ids) and not missing and any(k in EFFECT_KINDS for k in kinds),
                "an effect claim needs recorded evidence; missing or planned: %s"
                % (", ".join(missing) if missing else ("none cited" if not ids else "ok")),
            )

    measurement = dict_of(doc.get("measurement"))
    c.check(
        "measurement.requirements",
        nonempty(measurement.get("requirements")),
        "measurement.requirements names the measurement requirements (issue #34 / #18)",
    )
    metrics = dict_of(measurement.get("metrics"))
    for metric in MEASUREMENT_METRICS:
        entry = metrics.get(metric)
        if not isinstance(entry, dict):
            c.check(
                "measurement." + metric,
                False,
                "measurement.metrics.%s is required: pending with value null and a note, or recorded with a value and evidence_ids" % metric,
            )
            continue
        status = entry.get("status")
        c.check(
            "measurement.%s.status" % metric,
            status in MEASUREMENT_STATUSES,
            "measurement.metrics.%s.status must be recorded or pending" % metric,
        )
        if status == "pending":
            note = entry.get("note") if isinstance(entry.get("note"), str) else ""
            c.check(
                "measurement.%s.placeholder" % metric,
                entry.get("value") is None and "待 #18 实测" in note,
                "a pending metric keeps value null (never 0 or a guess) and a note marking it 待 #18 实测",
            )
        elif status == "recorded":
            c.check(
                "measurement.%s.value" % metric,
                number(entry.get("value")),
                "a recorded metric needs a numeric value",
            )
            ids = entry.get("evidence_ids") if isinstance(entry.get("evidence_ids"), list) else []
            missing = missing_ids(ids)
            c.check(
                "measurement.%s.evidence" % metric,
                bool(ids) and not missing,
                "a recorded metric needs recorded evidence; missing or planned: %s"
                % (", ".join(missing) if missing else ("none cited" if not ids else "ok")),
            )

    decision = dict_of(doc.get("decision"))
    decision_status = decision.get("status")
    c.check("decision.status", decision_status in DECISION_STATUSES, "decision.status is required")
    c.check("decision.note", nonempty(decision.get("note")), "decision.note is required")
    next_task = dict_of(doc.get("next_task"))
    if decision_status == "continue":
        c.check(
            "decision_without_next_task",
            nonempty(next_task.get("title")),
            "a continue decision names the next task",
        )

    if not granted:
        c.check(
            "unauthorized_trial",
            mode == "none" and trial_status == "not_started",
            "without authorization the trial stays not_started",
        )
        c.check(
            "unauthorized_validation",
            all(validation_summary.get(s) == "not_started" for s in MARKET_STEPS),
            "without authorization user and paid validation stay not_started",
        )
        c.check(
            "unauthorized_claim",
            not has_effect_claim,
            "no effect claim without authorization",
        )
        c.check(
            "unauthorized_decision",
            decision_status == "pending",
            "without authorization the decision stays pending",
        )

    stage = "ready"
    if "schema" in c.failed() or "opportunity_id" in c.failed() or "kind" in c.failed():
        stage = "invalid"
    elif not has_source:
        stage = "investigation"
    elif not granted:
        stage = "draft"
    elif any(
        r in c.failed()
        for r in (
            "effect_without_evidence",
            "trial_without_evidence",
            "simulated_trial_is_not_user_validation",
        )
    ) or any(r.startswith("validations.") and r.endswith(".evidence") for r in c.failed()) or any(
        r.startswith("measurement.") and (r.endswith(".evidence") or r.endswith(".value"))
        for r in c.failed()
    ):
        stage = "evidence_required"
    elif c.failed():
        stage = "refused"
    return build_report(doc, c, stage, validation_summary)


def build_report(doc, checker, stage, validation_summary=None):
    failed = checker.failed()
    ok = not failed
    doc = dict_of(doc)
    if ok:
        if stage == "draft":
            outcome = "awaiting_authorization"
            next_step = "request authorization from the owner"
        else:
            stage = "ready"
            outcome = "advance"
            next_task = dict_of(doc.get("next_task"))
            next_step = next_task.get("title") or "record the decision"
    elif stage == "investigation":
        outcome = "return_to_investigation"
        next_step = "add a problem source (issue, interview, public_feedback, ticket or observation)"
    elif stage == "draft":
        outcome = "refused_while_draft"
        next_step = "remove trial, market validation or effect claims until the owner authorizes them"
    elif stage == "evidence_required":
        outcome = "blocked_effect_claim"
        next_step = "record the evidence (harness prove) or remove the claim"
    else:
        outcome = "refused"
        next_step = "fix the failed rules"
    return {
        "schema": REPORT_SCHEMA,
        "opportunity_id": doc.get("opportunity_id"),
        "kind": doc.get("kind"),
        "ok": ok,
        "stage": stage,
        "outcome": outcome,
        "next": next_step,
        "failed_rules": failed,
        "validations": validation_summary or {},
        "rules": checker.rules,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("record", help="path to an opportunity JSON record")
    args = parser.parse_args(argv)
    try:
        with open(args.record, "r", encoding="utf-8") as fh:
            doc = json.load(fh)
    except (OSError, ValueError) as error:
        report = {
            "schema": REPORT_SCHEMA,
            "ok": False,
            "stage": "unreadable",
            "outcome": "refused",
            "failed_rules": ["unreadable"],
            "detail": str(error),
            "rules": [],
        }
        print(json.dumps(report, indent=2, ensure_ascii=False))
        return 2
    report = validate(doc)
    report["file"] = args.record
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
