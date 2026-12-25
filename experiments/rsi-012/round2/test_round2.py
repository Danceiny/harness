#!/usr/bin/env python3
"""Tests for RSI-012 round 2 (issue #32): the v2 checker, v1 compatibility, policy refusals, the
freeze, the decision rule, the recorded report, and a fresh replay of `round2.py` against the
built harness binary (it runs `harness rsi reverify` twice, so it takes a few minutes).

Python 3 standard library only. Nothing here touches a real `~/.harness`.

    python3 experiments/rsi-012/round2/test_round2.py --bin target/debug/harness
"""
import argparse
import copy
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import round2  # noqa: E402
import freeze_round2  # noqa: E402

V2 = HERE / "shared" / "approval-gap.py"
V1 = round2.RSI012 / "shared" / "approval-gap.py"
RECORDED = HERE / "results" / "report.json"
RECORDED_MD = HERE / "results" / "report.md"


def run(cmd, cwd=None):
    return subprocess.run(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)


def check(checker, policy, files, subject, tmp):
    d = pathlib.Path(tempfile.mkdtemp(dir=tmp))
    for rel, text in files.items():
        p = d / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")
    pol = d / "policy.json"
    pol.write_text(json.dumps(policy), encoding="utf-8")
    return run(["python3", str(checker), "--policy", str(pol), "--repo", str(d)] + ([subject] if subject else []))


def test_v2_semantics(tmp):
    c = json.loads((HERE / "policies" / "cinder-quay.json").read_text(encoding="utf-8"))
    b = "---\nbulletin: 1\nauthor: quill\n---\n# 1\n"

    def so(who, verdict="approved", subject="1"):
        return "---\nbulletin: %s\nsigner: %s\nverdict: %s\n---\n" % (subject, who, verdict)
    ok = check(V2, c, {"bulletins/1.md": b, "signoffs/x.md": so("rhea"), "signoffs/y.md": so("sol")}, "bulletins/1.md", tmp)
    assert ok.returncode == 0, ok.stdout
    # records are matched by their subject field, not their file name
    named = check(V2, c, {"bulletins/1.md": b, "signoffs/anything.md": so("uma"), "signoffs/else.md": so("rhea")}, "bulletins/1.md", tmp)
    assert named.returncode == 0, named.stdout
    # one seat holding both roles fills one; the same seat twice counts once
    for files in ({"signoffs/a.md": so("uma")}, {"signoffs/a.md": so("rhea"), "signoffs/b.md": so("Rhea")}):
        files = dict(files, **{"bulletins/1.md": b})
        p = check(V2, c, files, "bulletins/1.md", tmp)
        assert p.returncode == 1 and "approval gap" in p.stdout, p.stdout
    # a role claimed in the record is not a role: only the policy's roles map grants one
    claimed = check(V2, c, {"bulletins/1.md": b, "signoffs/a.md": so("rhea"),
                            "signoffs/b.md": "---\nbulletin: 1\nsigner: tarn\nrole: legal\nverdict: approved\n---\n"},
                    "bulletins/1.md", tmp)
    assert claimed.returncode == 1, claimed.stdout
    # named approvers
    named_policy = dict(c, required_roles=[], roles={}, required_approvers=["rhea", "sol"])
    p = check(V2, named_policy, {"bulletins/1.md": b, "signoffs/a.md": so("rhea"), "signoffs/b.md": so("tarn")}, "bulletins/1.md", tmp)
    assert p.returncode == 1 and "sol" in p.stdout, p.stdout
    # a sweep with no subject checks every bulletin
    sweep = check(V2, c, {"bulletins/1.md": b, "bulletins/2.md": b.replace("bulletin: 1", "bulletin: 2"),
                          "signoffs/a.md": so("rhea"), "signoffs/b.md": so("sol")}, None, tmp)
    assert sweep.returncode == 1 and "bulletins/2.md" in sweep.stdout, sweep.stdout
    return "v2: roles on distinct seats, records by subject field, duplicates once, roles from policy only, named approvers, sweep"


def test_v1_compatibility(tmp):
    # round 1's synthetic cases and A's and B's frozen cases give the same answers under v1 and v2
    p1 = run(["python3", str(round2.RSI012 / "shared" / "synthetic-tests.py"), "--checker", str(V2), "--json"])
    assert json.loads(p1.stdout)["passed"] == json.loads(p1.stdout)["total"], p1.stdout
    for key in ("A", "B"):
        o = round2.ORGS[key]
        for case in json.loads(o["cases"].read_text(encoding="utf-8"))["cases"]:
            answers = []
            for checker in (V1, V2):
                d = pathlib.Path(tempfile.mkdtemp(dir=tmp))
                for rel, text in case["files"].items():
                    (d / rel).parent.mkdir(parents=True, exist_ok=True)
                    (d / rel).write_text(text, encoding="utf-8")
                proc = run(["python3", str(checker), "--policy", str(o["policy_v1"]), "--repo", str(d)] + list(case.get("args", [])))
                answers.append(proc.returncode)
            assert answers[0] == answers[1], (key, case["id"], answers)
    # A's and B's policy files are round 1's, byte for byte
    assert round2.ORGS["A"]["policy_v2"] == round2.ORGS["A"]["policy_v1"]
    assert round2.ORGS["B"]["policy_v2"] == round2.ORGS["B"]["policy_v1"]
    return "v1 policies: round 1's synthetic cases, A's and B's frozen cases answer the same under v1 and v2"


def test_policy_refusals(tmp):
    c = json.loads((HERE / "policies" / "cinder-quay.json").read_text(encoding="utf-8"))
    files = {"bulletins/1.md": "---\nbulletin: 1\nauthor: quill\n---\n"}
    bad = [
        dict(c, approvals_required=0),
        dict(c, approvals_required="2"),
        dict(c, required_roles=["editor", "editor"]),
        dict(c, required_roles=["auditor"]),
        dict(c, roles={"rhea": "editor"}),
        dict(c, approver_required="rhea"),
        dict(c, schema="harness.approval-gap.policy/v3"),
    ]
    for policy in bad:
        p = check(V2, policy, files, "bulletins/1.md", tmp)
        assert p.returncode == 2, (policy, p.stdout, p.stderr)
    # round 1's checker refuses a v2 policy instead of misreading it
    assert check(V1, c, files, "bulletins/1.md", tmp).returncode == 2
    return "policy refusals: bad counts, duplicate or unheld roles, malformed roles, v1 field in v2, unknown schema; v1 refuses v2"


def test_freeze_detects_tampering(tmp):
    assert freeze_round2.check_freeze() == [], freeze_round2.check_freeze()
    doc = json.loads(freeze_round2.FREEZE.read_text(encoding="utf-8"))
    assert doc["b_tests"]["sha256"] == freeze_round2.round1_b_sha()
    assert freeze_round2.check_freeze(started_at="2026-01-01T00:00:00Z"), "a start before the freeze must be refused"
    for mutate, needle in ((lambda d: d["c_cases"].update(sha256="0" * 64), "c_cases"),
                           (lambda d: d["holdout"]["checks"].update({"lib.sh": "0" * 64}), "holdout checks"),
                           (lambda d: d["decision_rule"].update(text="changed"), "decision rule"),
                           (lambda d: d["b_tests"].update(sha256="0" * 64), "b_tests")):
        tampered = copy.deepcopy(doc)
        mutate(tampered)
        path = pathlib.Path(tmp) / "FREEZE.json"
        path.write_text(json.dumps(tampered), encoding="utf-8")
        problems = freeze_round2.check_freeze(freeze_path=path)
        assert any(needle in p for p in problems), (needle, problems)
    return "freeze: B's tests are round 1's; a late freeze and edited cases, checks, rule or B tests are refused"


def test_decision_rule():
    recorded = json.loads(RECORDED.read_text(encoding="utf-8"))
    m, v = recorded["metrics"], recorded["verifier"]
    assert round2.apply_decision(m, v)["outcome"] == "v2_verified_for_wider_trial"
    rejected = copy.deepcopy(v)
    rejected["v2"]["decision"] = "reject"
    assert round2.apply_decision(m, rejected)["outcome"] == "keep_v1"
    tuned_ok = copy.deepcopy(v)
    tuned_ok["tuned"]["decision"] = "accept"
    assert round2.apply_decision(m, tuned_ok)["outcome"] == "keep_v1"
    regress = copy.deepcopy(m)
    regress["B"]["general_v2"]["false_block"]["blocked_legitimate"] = 1
    assert round2.apply_decision(regress, v)["outcome"] == "keep_v1"
    no_gain = copy.deepcopy(m)
    no_gain["C"]["general_v2"]["missed_review"]["allowed_illegitimate"] = m["C"]["general_v1"]["missed_review"]["allowed_illegitimate"]
    assert round2.apply_decision(no_gain, v)["outcome"] == "keep_v1"
    return "decision rule: any of verifier reject, tuned accepted, A/B regression or no gain for C keeps v1"


def test_recorded_report():
    r = json.loads(RECORDED.read_text(encoding="utf-8"))
    assert r["schema"] == round2.SCHEMA and r["result"] == "pass"
    round2.verify_report(r)
    md = RECORDED_MD.read_text(encoding="utf-8")
    assert "| general_v2 | 0/8 | 0/5 | 0/0 | 0/7 | 0/11 | 0/5 | 0 |" in md, md
    for marker in ("/private/", "/var/folders", "/Users/", "/home/", "/tmp/"):
        assert marker not in md
    return "recorded report: invariants hold, no machine paths"


def test_replay_end_to_end(tmp, bin_path):
    out = os.path.join(tmp, "replay-out")
    proc = run([sys.executable, str(HERE / "round2.py"), "--bin", bin_path, "--root", os.path.join(tmp, "replay"), "--out", out])
    assert proc.returncode == 0, proc.stdout + proc.stderr
    fresh = json.loads(pathlib.Path(out, "report.json").read_text(encoding="utf-8"))
    recorded = json.loads(RECORDED.read_text(encoding="utf-8"))
    round2.verify_report(fresh)
    assert round2.summary_table(fresh) == round2.summary_table(recorded), (round2.summary_table(fresh), round2.summary_table(recorded))
    for key in ("decision", "configuration_cost", "freeze"):
        assert fresh[key] == recorded[key], key
    for arm in ("v2", "tuned"):
        for field in ("decision", "base_mean", "candidate_mean", "mean_delta", "flips"):
            assert fresh["verifier"][arm][field] == recorded["verifier"][arm][field], (arm, field)
    return "fresh replay: %s" % proc.stdout.strip().splitlines()[-1]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--bin", default=str(HERE.parent.parent.parent / "target" / "debug" / "harness"))
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--no-replay", action="store_true", help="skip the fresh replay (unit tests and the recorded report only)")
    args = parser.parse_args(argv)
    bin_path = os.path.abspath(args.bin)
    if not os.access(bin_path, os.X_OK):
        print("rsi012 round2 tests: harness binary not found: %s" % bin_path, file=sys.stderr)
        return 2
    tmp = tempfile.mkdtemp(prefix="rsi012-round2-tests-")
    results = []
    try:
        results.append(("test_v2_semantics", test_v2_semantics(tmp)))
        results.append(("test_v1_compatibility", test_v1_compatibility(tmp)))
        results.append(("test_policy_refusals", test_policy_refusals(tmp)))
        results.append(("test_freeze_detects_tampering", test_freeze_detects_tampering(tmp)))
        results.append(("test_decision_rule", test_decision_rule()))
        results.append(("test_recorded_report", test_recorded_report()))
        if not args.no_replay:
            results.append(("test_replay_end_to_end", test_replay_end_to_end(tmp, bin_path)))
    except (AssertionError, round2.PilotError) as exc:
        print("not ok - %r" % (exc,), file=sys.stderr)
        print("scratch: %s" % tmp, file=sys.stderr)
        return 1
    if not args.keep:
        shutil.rmtree(tmp, ignore_errors=True)
    for name, detail in results:
        print("ok - %s: %s" % (name, detail))
    print("rsi012 round2 tests: %d/%d passed" % (len(results), len(results)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
