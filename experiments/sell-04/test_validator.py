#!/usr/bin/env python3
"""Tests for validate_opportunity.py and the SELL-04 replay scripts (issue #35).

Every refusal path of the validator is exercised on a modified copy of the worked
example record (opportunity.json); the replay script is run against the built
harness binary in a scratch HARNESS_HOME (never the real one). Python 3 standard
library only.

    python3 experiments/sell-04/test_validator.py --bin target/debug/harness
"""

import argparse
import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
VALIDATOR = os.path.join(HERE, "validate_opportunity.py")
REPLAY = os.path.join(HERE, "replay_sell04.sh")
EXAMPLE = os.path.join(HERE, "opportunity.json")


def run_validator(doc, tmpdir, name="case.json"):
    path = os.path.join(tmpdir, name)
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(doc, fh)
    proc = subprocess.run(
        [sys.executable, VALIDATOR, path], capture_output=True, text=True
    )
    try:
        report = json.loads(proc.stdout)
    except ValueError:
        report = {"raw": proc.stdout, "err": proc.stderr}
    return proc.returncode, report


def example():
    with open(EXAMPLE, "r", encoding="utf-8") as fh:
        return json.load(fh)


def failed(report):
    return report.get("failed_rules") or []


def test_valid_example(tmp):
    code, report = run_validator(example(), tmp)
    assert code == 0, report
    assert report["ok"] is True and report["stage"] == "ready", report
    assert report["outcome"] == "advance"
    assert report["validations"] == {"technical": "passed", "user": "not_started", "paid": "not_started"}
    return "valid example: ok, ready, technical passed / user not_started / paid not_started"


def test_missing_source_returns_to_investigation(tmp):
    doc = example()
    doc["problem"]["source"] = []
    code, report = run_validator(doc, tmp)
    assert code == 1 and "problem.source" in failed(report), report
    assert report["stage"] == "investigation", report
    assert report["outcome"] == "return_to_investigation", report
    return "missing source: exit 1, stage investigation, outcome return_to_investigation"


def test_source_without_ref_is_missing(tmp):
    doc = example()
    doc["problem"]["source"] = [{"type": "issue", "ref": ""}]
    code, report = run_validator(doc, tmp)
    assert code == 1 and "problem.source" in failed(report), report
    assert report["outcome"] == "return_to_investigation", report
    return "source without a ref: refused, back to investigation"


def test_effect_claim_without_evidence_blocked(tmp):
    doc = example()
    doc["claims"] = [{"kind": "effect", "statement": "saves 30%", "evidence_ids": []}]
    code, report = run_validator(doc, tmp)
    assert code == 1 and "effect_without_evidence" in failed(report), report
    assert report["stage"] == "evidence_required", report
    assert report["outcome"] == "blocked_effect_claim", report
    return "effect claim without evidence: blocked_effect_claim"


def test_effect_claim_with_planned_evidence_blocked(tmp):
    doc = example()
    doc["evidence"].append({"id": "E-20261221-aaaaaa", "kind": "trial_real", "status": "planned", "claim": "planned"})
    doc["claims"] = [{"kind": "effect", "statement": "proven", "evidence_ids": ["E-20261221-aaaaaa"]}]
    code, report = run_validator(doc, tmp)
    assert code == 1 and "effect_without_evidence" in failed(report), report
    assert report["outcome"] == "blocked_effect_claim", report
    return "effect claim citing only planned evidence: blocked_effect_claim"


def test_technical_pass_without_evidence_blocked(tmp):
    doc = example()
    doc["validations"]["technical"] = {"status": "passed", "evidence_ids": []}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "validations.technical.evidence" in failed(report), report
    assert report["outcome"] == "blocked_effect_claim", report
    return "technical pass without evidence: refused, evidence required"


def test_unauthorized_trial_stays_draft(tmp):
    doc = example()
    doc["authorization"] = {"status": "pending", "ref": ""}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "unauthorized_trial" in failed(report), report
    assert report["stage"] == "draft" and report["outcome"] == "refused_while_draft", report
    return "unauthorized record with a completed trial: refused while draft"


def test_unauthorized_effect_claim_refused(tmp):
    doc = example()
    doc["authorization"] = {"status": "not_requested"}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "unauthorized_claim" in failed(report), report
    assert report["stage"] == "draft", report
    return "unauthorized record with an effect claim: refused while draft"


def test_valid_draft_awaiting_authorization(tmp):
    doc = example()
    doc["authorization"] = {"status": "pending"}
    doc["trial"] = {"mode": "none", "status": "not_started", "evidence_ids": []}
    doc["validations"]["technical"] = {"status": "passed", "evidence_ids": ["E-20261221-bbbbbb"]}
    doc["evidence"].append({"id": "E-20261221-bbbbbb", "kind": "measurement", "status": "recorded", "claim": "measured"})
    doc["validations"]["user"] = {"status": "not_started", "evidence_ids": []}
    doc["validations"]["paid"] = {"status": "not_started", "evidence_ids": []}
    doc["claims"] = [{"kind": "internal", "statement": "internal note", "evidence_ids": []}]
    doc["decision"] = {"status": "pending", "note": "waiting for the owner"}
    doc["next_task"] = {}
    code, report = run_validator(doc, tmp)
    assert code == 0 and report["ok"] is True, report
    assert report["stage"] == "draft" and report["outcome"] == "awaiting_authorization", report
    return "valid draft without authorization: ok, stays draft, awaiting_authorization"


def test_simulated_trial_is_not_user_validation(tmp):
    doc = example()
    doc["validations"]["user"] = {"status": "passed", "evidence_ids": [doc["trial"]["evidence_ids"][0]]}
    code, report = run_validator(doc, tmp)
    assert code == 1, report
    assert "simulated_trial_is_not_user_validation" in failed(report), report
    return "simulated trial cited as user validation: refused"


def test_user_validation_needs_user_evidence(tmp):
    doc = example()
    doc["evidence"].append({"id": "E-20261221-cccccc", "kind": "demo", "status": "recorded", "claim": "demo"})
    doc["validations"]["user"] = {"status": "passed", "evidence_ids": ["E-20261221-cccccc"]}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "validations.user.evidence" in failed(report), report
    return "user validation with only demo evidence: refused"


def test_user_validation_with_user_evidence_passes(tmp):
    doc = example()
    doc["evidence"].append({"id": "E-20261221-dddddd", "kind": "user_validation", "status": "recorded", "claim": "two users adopted"})
    doc["validations"]["user"] = {"status": "passed", "evidence_ids": ["E-20261221-dddddd"]}
    code, report = run_validator(doc, tmp)
    assert code == 0, report
    assert report["validations"]["user"] == "passed" and report["validations"]["paid"] == "not_started"
    return "user validation with recorded user_validation evidence: ok, kept apart from paid"


def test_paid_validation_needs_payment(tmp):
    doc = example()
    doc["validations"]["paid"] = {"status": "passed", "evidence_ids": [doc["trial"]["evidence_ids"][0]]}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "validations.paid.evidence" in failed(report), report
    doc["evidence"].append({"id": "E-20261221-eeeeee", "kind": "payment", "status": "recorded", "claim": "paid invoice"})
    doc["validations"]["paid"] = {"status": "passed", "evidence_ids": ["E-20261221-eeeeee"]}
    code, report = run_validator(doc, tmp)
    assert code == 0, report
    return "paid validation: refused without payment evidence, ok with it"


def test_external_cannot_skip_market_steps(tmp):
    doc = example()
    doc["validations"]["user"] = {"status": "not_applicable", "evidence_ids": []}
    doc["validations"]["paid"] = {"status": "not_applicable", "evidence_ids": []}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "external_cannot_skip_market" in failed(report), report
    return "external opportunity skipping market steps: refused"


def test_internal_refactor_can_skip_market_steps(tmp):
    doc = example()
    doc["kind"] = "internal_refactor"
    doc["trial"] = {"mode": "none", "status": "not_started", "evidence_ids": []}
    doc["validations"]["user"] = {"status": "not_applicable", "evidence_ids": []}
    doc["validations"]["paid"] = {"status": "not_applicable", "evidence_ids": []}
    doc["claims"] = [{"kind": "internal", "statement": "less waiting inside the repo", "evidence_ids": [doc["evidence"][1]["id"]]}]
    code, report = run_validator(doc, tmp)
    assert code == 0 and report["ok"] is True, report
    assert report["validations"]["user"] == "not_applicable"
    return "internal refactor skipping market steps: ok"


def test_trial_completed_without_evidence(tmp):
    doc = example()
    doc["trial"]["evidence_ids"] = []
    code, report = run_validator(doc, tmp)
    assert code == 1 and "trial_without_evidence" in failed(report), report
    return "completed trial without evidence: refused"


def pending(note="待 #18 实测: wait minutes per qualified delivery for the full make verify, concurrent vs serial"):
    """A pending #18 metric built here, so these tests do not depend on what the worked example records."""
    return {"status": "pending", "value": None, "note": note}


def test_measurement_pending_placeholders_are_not_results(tmp):
    doc = example()
    metrics = doc["measurement"]["metrics"]
    assert set(metrics) == {"wait_minutes", "rerun_count", "human_minutes", "misused_result_count"}, metrics
    for name in metrics:
        metrics[name] = pending("待 #18 实测: %s" % name)
    code, report = run_validator(doc, tmp)
    assert code == 0 and report["ok"] is True, report
    assert report["stage"] == "ready", report
    return "four #18 metrics as pending placeholders (value null, note 待 #18 实测): valid, missing data is not read as a result"


def test_measurement_pending_note_must_mark_it_pending(tmp):
    doc = example()
    doc["measurement"]["metrics"]["wait_minutes"] = pending("no measurement yet")
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.wait_minutes.placeholder" in failed(report), report
    assert report["stage"] == "refused", report
    return "pending metric whose note does not say 待 #18 实测: refused"


def test_measurement_pending_must_not_carry_a_value(tmp):
    doc = example()
    doc["measurement"]["metrics"]["wait_minutes"] = dict(pending(), value=0)
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.wait_minutes.placeholder" in failed(report), report
    doc = example()
    doc["measurement"]["metrics"]["human_minutes"] = dict(pending("待 #18 实测: human minutes per delivery"), value=12.5)
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.human_minutes.placeholder" in failed(report), report
    return "pending metric carrying a value (0 or 12.5): refused, a placeholder is never a result"


def test_worked_example_records_the_18_metrics(tmp):
    doc = example()
    recorded = {e["id"] for e in doc["evidence"] if e["status"] == "recorded"}
    for name, entry in doc["measurement"]["metrics"].items():
        assert entry["status"] == "recorded" and isinstance(entry["value"], (int, float)), (name, entry)
        assert entry["evidence_ids"] and set(entry["evidence_ids"]) <= recorded, (name, entry)
        assert "full-gate-metrics.json" in entry["note"], (name, entry)
    assert "not a team's human time" in doc["measurement"]["metrics"]["human_minutes"]["note"]
    code, report = run_validator(doc, tmp)
    assert code == 0 and report["ok"] is True, report
    return "worked example records the four #18 metrics from full-gate-metrics.json, each backed by recorded evidence"


def test_measurement_recorded_needs_a_numeric_value(tmp):
    doc = example()
    doc["measurement"]["metrics"]["wait_minutes"] = {
        "status": "recorded",
        "value": None,
        "note": "wait measured",
        "evidence_ids": [doc["evidence"][1]["id"]],
    }
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.wait_minutes.value" in failed(report), report
    assert report["stage"] == "evidence_required", report
    assert report["outcome"] == "blocked_effect_claim", report
    return "recorded metric without a numeric value: refused, evidence_required / blocked_effect_claim"


def test_measurement_recorded_needs_recorded_evidence(tmp):
    doc = example()
    doc["measurement"]["metrics"]["rerun_count"] = {
        "status": "recorded",
        "value": 0,
        "note": "no reruns",
        "evidence_ids": [],
    }
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.rerun_count.evidence" in failed(report), report
    assert report["stage"] == "evidence_required" and report["outcome"] == "blocked_effect_claim", report

    doc["evidence"].append({"id": "E-20261221-ff0001", "kind": "measurement", "status": "planned", "claim": "planned only"})
    doc["measurement"]["metrics"]["rerun_count"]["evidence_ids"] = ["E-20261221-ff0001"]
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.rerun_count.evidence" in failed(report), report
    assert report["stage"] == "evidence_required", report

    doc["evidence"].append({"id": "E-20261221-ff0002", "kind": "measurement", "status": "recorded", "claim": "rerun count recorded"})
    doc["measurement"]["metrics"]["rerun_count"]["evidence_ids"] = ["E-20261221-ff0002"]
    code, report = run_validator(doc, tmp)
    assert code == 0 and report["ok"] is True, report
    return "recorded metric: refused with no or planned evidence, ok with a recorded evidence id"


def test_measurement_section_is_required(tmp):
    doc = example()
    del doc["measurement"]
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.requirements" in failed(report), report
    assert "measurement.wait_minutes" in failed(report), report
    assert report["stage"] == "refused", report
    return "record without the measurement section: refused (requirements and four #18 metrics are required)"


def test_measurement_status_is_limited(tmp):
    doc = example()
    doc["measurement"]["metrics"]["human_minutes"] = {"status": "measured", "value": 3, "note": "measured"}
    code, report = run_validator(doc, tmp)
    assert code == 1 and "measurement.human_minutes.status" in failed(report), report
    return "metric status outside recorded/pending: refused"


def test_duplicate_task_refused(tmp):
    doc = example()
    doc["tasks"].append(dict(doc["tasks"][0]))
    code, report = run_validator(doc, tmp)
    assert code == 1 and "duplicate_task" in failed(report), report
    return "duplicate task_id: refused"


def test_bad_schema_and_unreadable(tmp):
    doc = example()
    doc["schema"] = "harness.sell.opportunity/v0"
    code, report = run_validator(doc, tmp)
    assert code == 1 and "schema" in failed(report) and report["stage"] == "invalid", report
    bad = os.path.join(tmp, "bad.json")
    with open(bad, "w") as fh:
        fh.write("{not json")
    proc = subprocess.run([sys.executable, VALIDATOR, bad], capture_output=True, text=True)
    assert proc.returncode == 2, proc.returncode
    proc = subprocess.run([sys.executable, VALIDATOR, os.path.join(tmp, "missing.json")], capture_output=True, text=True)
    assert proc.returncode == 2, proc.returncode
    return "wrong schema: invalid; unreadable or missing file: exit 2"


def test_replay_idempotent_and_resume(binary, tmp):
    root = os.path.join(tmp, "replay")
    env = dict(os.environ)
    env["SELL04_STOP_AFTER"] = "demo"
    def run(extra_env=None):
        run_env = dict(os.environ)
        run_env.update(extra_env or {})
        proc = subprocess.run(
            ["sh", REPLAY, "--bin", binary, "--root", root],
            capture_output=True, text=True, env=run_env,
        )
        return proc.returncode, proc.stdout, proc.stderr

    code, out, err = run({"SELL04_STOP_AFTER": "demo"})
    assert code == 0, "first run (interrupted after demo) exit=%d\nstdout:\n%s\nstderr:\n%s" % (code, out, err)
    assert "interrupted after demo" in out, "first run has no interrupt marker; stdout:\n%s" % out
    assert "step_trial" not in out, "first run went past the interrupt; stdout:\n%s" % out

    code, out, err = run()
    assert code == 0, "second run (resume) exit=%d\nstdout:\n%s\nstderr:\n%s" % (code, out, err)
    created = out.count("task_created")
    assert created == 2, "second run created %d tasks (want 2: trial + next)\nstdout:\n%s" % (created, out)
    assert "task_exists" in out and "step_measure=done (resumed" in out, "second run did not reuse the closed tasks; stdout:\n%s" % out
    assert "step_trial=done" in out, "second run did not finish the trial step; stdout:\n%s" % out
    checked = out.count("handoff_check task=")
    assert checked >= 4, "second run checked only %d handoffs (want >= 4: resumed tasks + checkpoints)\nstdout:\n%s" % (checked, out)

    code, out, err = run()
    assert code == 0, "third run exit=%d\nstdout:\n%s\nstderr:\n%s" % (code, out, err)
    created = out.count("task_created")
    assert created == 0, "third run created %d tasks (want 0)\nstdout:\n%s" % (created, out)
    again = out.count("evidence_exists")
    assert again >= 1, "third run recorded evidence again (evidence_exists=%d)\nstdout:\n%s" % (again, out)

    index = os.path.join(root, "home", "engineers", "default", "evidence", "sell04", "index.jsonl")
    rows = [line for line in open(index, encoding="utf-8").read().splitlines() if line.strip()]
    assert len(rows) == 5, "evidence rows after three runs: %d (want 5)\n%s" % (len(rows), "\n".join(rows))
    result = json.load(open(os.path.join(root, "replay-result.json"), encoding="utf-8"))
    assert result["ok"] is True, "replay result not ok: %r" % (result,)
    assert len(result["tasks"]) == 4, "replay result tasks: %r" % (result["tasks"],)
    assert result["tasks"]["package-seller-workflow-pack"]["state"] in ("active", "queued"), "next task state: %r" % (result["tasks"],)
    tasks = subprocess.run([binary, "task", "list", "--all", "--json"], capture_output=True, text=True, env={
        **os.environ, "HARNESS_HOME": os.path.join(root, "home"), "HOME": os.path.join(root, "user"),
        "HARNESS_NOW": "2026-12-21T10:00:00Z", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
    }, cwd=os.path.join(root, "repo"))
    listed = json.loads(tasks.stdout) if tasks.stdout.strip() else []
    ids = [t["id"] for t in listed]
    assert len(listed) == 4, "task list has %d tasks (want 4): %r; exit=%d err=%s" % (len(listed), ids, tasks.returncode, tasks.stderr)
    return "replay: interrupted after demo, resumed, third run creates 0 tasks / 0 evidence; 4 tasks total"


TESTS = [
    test_valid_example,
    test_missing_source_returns_to_investigation,
    test_source_without_ref_is_missing,
    test_effect_claim_without_evidence_blocked,
    test_effect_claim_with_planned_evidence_blocked,
    test_technical_pass_without_evidence_blocked,
    test_unauthorized_trial_stays_draft,
    test_unauthorized_effect_claim_refused,
    test_valid_draft_awaiting_authorization,
    test_simulated_trial_is_not_user_validation,
    test_user_validation_needs_user_evidence,
    test_user_validation_with_user_evidence_passes,
    test_paid_validation_needs_payment,
    test_external_cannot_skip_market_steps,
    test_internal_refactor_can_skip_market_steps,
    test_trial_completed_without_evidence,
    test_measurement_pending_placeholders_are_not_results,
    test_measurement_pending_note_must_mark_it_pending,
    test_measurement_pending_must_not_carry_a_value,
    test_worked_example_records_the_18_metrics,
    test_measurement_recorded_needs_a_numeric_value,
    test_measurement_recorded_needs_recorded_evidence,
    test_measurement_section_is_required,
    test_measurement_status_is_limited,
    test_duplicate_task_refused,
    test_bad_schema_and_unreadable,
]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--bin", default=os.path.join(HERE, "..", "..", "target", "debug", "harness"))
    parser.add_argument("--skip-replay", action="store_true")
    args = parser.parse_args()
    tmp = tempfile.mkdtemp(prefix="sell04-test-")
    passed = 0
    failed_cases = []
    try:
        for test in TESTS:
            try:
                message = test(tmp)
                passed += 1
                print("ok - %s: %s" % (test.__name__, message))
            except AssertionError as error:
                failed_cases.append(test.__name__)
                print("not ok - %s: %s" % (test.__name__, error))
        if not args.skip_replay:
            binary = os.path.abspath(args.bin)
            if not os.path.isfile(binary):
                failed_cases.append("test_replay_idempotent_and_resume")
                print("not ok - test_replay_idempotent_and_resume: no harness binary at %s" % binary)
            else:
                try:
                    message = test_replay_idempotent_and_resume(binary, tmp)
                    passed += 1
                    print("ok - test_replay_idempotent_and_resume: %s" % message)
                except AssertionError as error:
                    failed_cases.append("test_replay_idempotent_and_resume")
                    print("not ok - test_replay_idempotent_and_resume: %s" % error)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    total = passed + len(failed_cases)
    print("validator tests: %d/%d passed" % (passed, total))
    return 0 if not failed_cases else 1


if __name__ == "__main__":
    sys.exit(main())
