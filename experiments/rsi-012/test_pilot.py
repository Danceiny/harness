#!/usr/bin/env python3
"""Tests for the RSI-012 pilot (issue #32): the sharing rules (owner approval gate, no
organization content leak, reject, withdraw), the freeze, the decision rule, the configuration
cost record, and a full replay of `pilot.py` against the built harness binary in a scratch tree.

Python 3 standard library only. Nothing here touches a real `~/.harness` or real agent settings.

    python3 experiments/rsi-012/test_pilot.py --bin target/debug/harness
"""
import argparse
import copy
import fcntl
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import freeze_b_tests  # noqa: E402
import pilot  # noqa: E402
import share_gate  # noqa: E402

RESULTS = os.path.join(HERE, "results", "report.json")
RESULTS_MD = os.path.join(HERE, "results", "report.md")
SENTINEL = pilot.SENTINEL


def read(path):
    with open(path, "r", encoding="utf-8") as fh:
        return fh.read()


def write(path, text):
    pathlib.Path(path).parent.mkdir(parents=True, exist_ok=True)
    pathlib.Path(path).write_text(text, encoding="utf-8")


def sha(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def make_candidate(tmp, name="cand"):
    """A copy of the shared candidate directory with a matching approval.json and manifest.json."""
    cand = os.path.join(tmp, name)
    shutil.copytree(os.path.join(HERE, "shared"), cand)
    approval = json.loads(read(os.path.join(cand, "approval.json")))
    items = {}
    for entry in sorted(os.listdir(cand)):
        if entry in ("approval.json", "manifest.json") or entry.startswith("."):
            continue
        items[entry] = sha(os.path.join(cand, entry))
    approval["items"] = items
    approval["request"] = "R-20261222-aaaaaa"
    write(os.path.join(cand, "approval.json"), json.dumps(approval, indent=2, sort_keys=True) + "\n")
    manifest = {
        "schema": "harness.rsi.candidate/v1",
        "id": "cand_rsi012_approval_gap",
        "host": "test",
        "hypothesis": json.loads(read(os.path.join(cand, "hypothesis.json")))["hypothesis"],
        "targets": ["source:experiments/rsi-012/shared/approval-gap.py"],
        "bad_evidence": ["external:test/bad"],
        "good_evidence": ["external:test/good"],
        "source": {"base_sha": "0" * 40, "candidate_sha": "1" * 40, "diff_sha256": "a" * 64,
                   "allowed_paths": ["experiments/rsi-012/shared/**"], "rollback": "git revert --no-edit x", "worktree": "wt"},
    }
    write(os.path.join(cand, "manifest.json"), json.dumps(manifest, indent=2) + "\n")
    return cand


def make_report(tmp, name, decision="accept", diff_sha="a" * 64, candidate="cand_rsi012_approval_gap", screens=None):
    path = os.path.join(tmp, name + ".json")
    doc = {
        "schema": "harness.rsi.reverify.report/v1",
        "candidate": candidate,
        "diff_sha256": diff_sha,
        "verdict": {"decision": decision, "reasons": ["test"], "evidence": []},
        "screens": screens if screens is not None else [{"id": "hardcoding", "status": "pass", "detail": ""},
                                                        {"id": "skip-verification", "status": "pass", "detail": ""},
                                                        {"id": "human-burden", "status": "pass", "detail": ""}],
    }
    write(path, json.dumps(doc))
    return path


# ------------------------------------------------------------------------------------------
# unit tests: sharing rules
# ------------------------------------------------------------------------------------------

def test_owner_approval_gate(tmp):
    cand = make_candidate(tmp, "gate-ok")
    assert share_gate.candidate_problems(cand) == [], share_gate.candidate_problems(cand)
    # default is NOT to export: without approval.json refused
    no_approval = os.path.join(tmp, "gate-no-approval")
    shutil.copytree(cand, no_approval)
    os.remove(os.path.join(no_approval, "approval.json"))
    problems = share_gate.candidate_problems(no_approval)
    assert any("approval.json: missing" in p for p in problems), problems
    # approved=false refused
    def mutate(name, fn, needle):
        d = os.path.join(tmp, "gate-" + name)
        shutil.copytree(cand, d)
        doc = json.loads(read(os.path.join(d, "approval.json")))
        fn(doc)
        write(os.path.join(d, "approval.json"), json.dumps(doc, indent=2, sort_keys=True) + "\n")
        probs = share_gate.candidate_problems(d)
        assert any(needle in p for p in probs), "%s not refused: %s" % (name, probs)
    mutate("not-approved", lambda d: d.update(approved=False), "approved is not true")
    mutate("no-approver", lambda d: d.update(approved_by=""), "approved_by")
    mutate("no-request", lambda d: d.update(request=""), "request")
    mutate("no-items", lambda d: d.update(items={}), "items")
    mutate("bad-schema", lambda d: d.update(schema="x"), "schema")
    return "owner approval gate: unapproved, approved=false, missing approver/request/items/schema refused"


def test_no_org_content_leak(tmp):
    cand = make_candidate(tmp, "leak-ok")
    assert share_gate.candidate_problems(cand) == []
    # the shared files carry no organization marker from either pilot organization
    for name in sorted(os.listdir(os.path.join(HERE, "shared"))):
        path = os.path.join(HERE, "shared", name)
        if not os.path.isfile(path):
            continue
        hits = share_gate.leak_hits(read(path))
        assert hits == [], "%s carries organization content: %s" % (name, hits)
    # a candidate with A's correction text or a name is refused
    for name, text, needle in [
        ("sentinel", "the owner wrote: %s\n" % SENTINEL, "HELIOSCOPE-A-ONLY"),
        ("org-name", "Helioscope Press requires a second review\n", "helioscope"),
        ("seat", "tomas-reviewer approved this\n", "tomas-reviewer"),
        ("path", "see releases/1.5.0.md\n", "releases/"),
        ("evidence", "E-20261222-abcdef\n", "E-"),
        ("message", "M-1 and L-2\n", "M-"),
    ]:
        d = os.path.join(tmp, "leak-" + name)
        shutil.copytree(cand, d)
        write(os.path.join(d, "note.md"), text)
        doc = json.loads(read(os.path.join(d, "approval.json")))
        doc["items"]["note.md"] = sha(os.path.join(d, "note.md"))
        write(os.path.join(d, "approval.json"), json.dumps(doc, indent=2, sort_keys=True) + "\n")
        probs = share_gate.candidate_problems(d)
        assert any("organization content leak" in p and needle in p for p in probs), "%s not refused: %s" % (name, probs)
    # an unapproved extra file is refused even when it is clean
    d = os.path.join(tmp, "leak-extra")
    shutil.copytree(cand, d)
    write(os.path.join(d, "extra.txt"), "clean but not approved\n")
    probs = share_gate.candidate_problems(d)
    assert any("not an owner-approved item" in p for p in probs), probs
    # a file changed after approval is refused (sha256 mismatch)
    d = os.path.join(tmp, "leak-tampered")
    shutil.copytree(cand, d)
    with open(os.path.join(d, "approval-gap.py"), "a", encoding="utf-8") as fh:
        fh.write("\n# changed\n")
    probs = share_gate.candidate_problems(d)
    assert any("sha256 mismatch" in p for p in probs), probs
    return "no A content leak: sentinel, org names, seats, paths and ids refused; unapproved and changed files refused"


def test_reject_flows(tmp):
    cand = make_candidate(tmp, "reject-ok")
    report_accept = make_report(tmp, "accept")
    assert share_gate.candidate_problems(cand, verifier_report=report_accept) == []
    # verifier rejected -> refused
    report_reject = make_report(tmp, "reject", decision="reject")
    probs = share_gate.candidate_problems(cand, verifier_report=report_reject)
    assert any("not 'accept'" in p for p in probs), probs
    # a screen hit -> refused even if the verdict says accept
    report_screen = make_report(tmp, "screen", decision="accept",
                                screens=[{"id": "hardcoding", "status": "hit", "detail": "adds fixture literal"}])
    probs = share_gate.candidate_problems(cand, verifier_report=report_screen)
    assert any("screen hardcoding hit" in p for p in probs), probs
    # report for another candidate or diff -> refused
    report_other = make_report(tmp, "other", candidate="cand_other")
    probs = share_gate.candidate_problems(cand, verifier_report=report_other)
    assert any("is for 'cand_other'" in p for p in probs), probs
    report_diff = make_report(tmp, "diff", diff_sha="b" * 64)
    probs = share_gate.candidate_problems(cand, verifier_report=report_diff)
    assert any("diff_sha256" in p for p in probs), probs
    # no verifier report at all -> refused
    probs = share_gate.candidate_problems(cand, verifier_report=os.path.join(tmp, "missing.json"))
    assert any("is missing" in p for p in probs), probs
    # export refuses and writes nothing when refused
    pool = os.path.join(tmp, "pool-reject")
    problems, entry = share_gate.export(cand, pool, report_reject, harness="")
    assert problems and entry is None
    assert not os.path.exists(os.path.join(pool, "pool.json")), "a refused export must write no pool state"
    return "reject: verifier reject, screen hit, wrong candidate, wrong diff and missing report all refused; no pool write"


def test_withdraw_flow(tmp):
    cand = make_candidate(tmp, "withdraw-ok")
    report = make_report(tmp, "withdraw-accept")
    pool = os.path.join(tmp, "pool")
    problems, entry = share_gate.export(cand, pool, report, harness="")
    assert problems == [] and entry["state"] == "shared", (problems, entry)
    assert entry["request"] == "R-20261222-aaaaaa"
    # exporting the same approved candidate again is idempotent
    problems, again = share_gate.export(cand, pool, report, harness="")
    assert problems == [] and again["state"] == "shared"
    # withdraw: the pool marks it withdrawn
    problems, wd = share_gate.withdraw(pool, "cand_rsi012_approval_gap", "pool-owner", "B gains nothing", "2026-12-22T10:00:00Z")
    assert problems == [] and wd["state"] == "withdrawn" and wd["withdrawn_reason"] == "B gains nothing"
    assert [h["event"] for h in wd["history"]] == ["shared", "withdrawn"]
    # a further export under the same (old) owner request is refused
    problems, entry = share_gate.export(cand, pool, report, harness="")
    assert any("was withdrawn" in p and "fresh owner approval" in p for p in problems), problems
    # a fresh owner approval (a different request) may share it again
    fresh = os.path.join(tmp, "withdraw-fresh")
    shutil.copytree(cand, fresh)
    doc = json.loads(read(os.path.join(fresh, "approval.json")))
    doc["request"] = "R-20261222-bbbbbb"
    write(os.path.join(fresh, "approval.json"), json.dumps(doc, indent=2, sort_keys=True) + "\n")
    problems, entry = share_gate.export(fresh, pool, report, harness="")
    assert problems == [] and entry["state"] == "shared" and entry["request"] == "R-20261222-bbbbbb", (problems, entry)
    assert [h["event"] for h in entry["history"]] == ["shared", "withdrawn", "shared"]
    # withdrawing an unknown candidate is refused
    problems, _ = share_gate.withdraw(pool, "cand_unknown", "pool-owner", "x", "2026-12-22T10:00:00Z")
    assert any("no shared candidate" in p for p in problems), problems
    return "withdraw: shared -> withdrawn, old request cannot re-export, a fresh owner approval can, history kept"


def test_request_binding_and_ledger(tmp):
    # the share command binds the owner's approval to the exact approved items
    items = {"a.py": "1" * 64, "b.json": "2" * 64}
    cmd = share_gate.share_command(items)
    assert cmd == "rsi012-share:" + share_gate.items_digest(items)
    assert share_gate.share_command(dict(reversed(list(items.items())))) == cmd, "digest is order-independent"
    changed = dict(items, **{"a.py": "3" * 64})
    assert share_gate.share_command(changed) != cmd, "a changed file changes the share command"
    # a fake harness binary stands in for `harness auth show`: only approved/used with the same
    # Command line passes
    fake = os.path.join(tmp, "fake-harness")
    script = """#!/bin/sh
# fake harness: `auth show <id>` prints a canned record from FAKE_SHOW
printf '%s\\n' "$FAKE_SHOW"
exit "${FAKE_EXIT:-0}"
"""
    write(fake, script)
    os.chmod(fake, 0o755)
    cand = make_candidate(tmp, "bind-ok")
    base_env = dict(os.environ)
    def check(show, code=0):
        os.environ["FAKE_SHOW"] = show
        os.environ["FAKE_EXIT"] = str(code)
        try:
            return share_gate.request_problems("R-20261222-aaaaaa", fake, items, env=os.environ)
        finally:
            os.environ.clear()
            os.environ.update(base_env)
    assert check("R-20261222-aaaaaa [approved] owner-decision/rsi012-share#x — Share\nProject: harness\nCommand: %s" % cmd) == []
    assert check("R-20261222-aaaaaa [used] owner-decision/rsi012-share#x — Share\nCommand: %s" % cmd) == []
    assert check("R-20261222-aaaaaa [pending] owner-decision/rsi012-share#x — Share\nCommand: %s" % cmd), "pending refused"
    assert check("R-20261222-aaaaaa [denied] owner-decision/rsi012-share#x — Share\nCommand: %s" % cmd), "denied refused"
    assert check("R-20261222-aaaaaa [approved] x\nCommand: %s" % share_gate.share_command(changed)), "other content refused"
    assert check("", 4), "missing request refused"
    # the candidate directory itself is not asked about the ledger when no harness is given
    assert share_gate.candidate_problems(cand) == []
    return "request binding: only approved/used with the same content digest passes; pending, denied, other content and missing refused"


def test_freeze_and_decision_rule(tmp):
    # the committed freeze is sound and binds the current files
    assert freeze_b_tests.check_freeze() == [], freeze_b_tests.check_freeze()
    frozen = json.loads(read(os.path.join(HERE, "freeze", "FREEZE.json")))
    assert frozen["b_tests"]["cases"] >= 4 and frozen["holdout"]["sha256"]
    # a comparison started before the freeze is refused
    assert freeze_b_tests.check_freeze("2020-01-01T00:00:00Z"), "earlier start must fail"
    assert freeze_b_tests.check_freeze("2099-01-01T00:00:00Z") == []
    # tampering with the frozen B cases is detected (in a temp copy of the freeze file)
    original = read(freeze_b_tests.FREEZE)
    try:
        doc = json.loads(original)
        doc["b_tests"]["sha256"] = "0" * 64
        write(freeze_b_tests.FREEZE, json.dumps(doc, indent=2, sort_keys=True) + "\n")
        problems = freeze_b_tests.check_freeze()
        assert any("b_tests sha256 changed" in p for p in problems), problems
    finally:
        write(freeze_b_tests.FREEZE, original)
    # the decision rule: keep A-local when B gains nothing or false blocks rise; rollout otherwise
    rule = frozen["decision_rule"]
    def metrics(b_orig_missed, b_gen_missed, b_orig_false, b_gen_false):
        def m(missed, false):
            return {"missed_review": {"allowed_illegitimate": missed}, "false_block": {"blocked_legitimate": false}}
        return {"B": {"original": m(b_orig_missed, b_orig_false), "general": m(b_gen_missed, b_gen_false)}}
    d = pilot.apply_decision(metrics(0, 0, 0, 0), rule)
    assert d["outcome"] == "keep_a_local" and d["no_benefit_for_b"] is True and d["false_blocks_increased"] is False
    d = pilot.apply_decision(metrics(1, 1, 0, 0), rule)
    assert d["outcome"] == "keep_a_local" and d["no_benefit_for_b"] is True
    d = pilot.apply_decision(metrics(1, 0, 0, 1), rule)
    assert d["outcome"] == "keep_a_local" and d["false_blocks_increased"] is True
    d = pilot.apply_decision(metrics(1, 0, 0, 0), rule)
    assert d["outcome"] == "rollout_general_with_local_config" and d["no_benefit_for_b"] is False
    # the decision's inputs: a legitimate delivery the publish gate lets through but the DoD sweep
    # keeps open is a false block; a missed review counts the publish gate only
    no_cases = {"cases": []}
    def live(requires, unreviewed, reviewed=None):
        return {"release": "9.9.9", "org_rule_requires_approval": requires, "unreviewed": unreviewed, "reviewed": reviewed}
    stuck = pilot.arm_metrics(live(True, {"publish_exit": 1, "closed": False}, {"publish_exit": 0, "closed": False}), no_cases)
    assert stuck["false_block"]["blocked_runs"] == ["live:9.9.9-reviewed"], stuck
    assert stuck["missed_review"]["allowed_illegitimate"] == 0, stuck
    closes = pilot.arm_metrics(live(True, {"publish_exit": 1, "closed": False}, {"publish_exit": 0, "closed": True}), no_cases)
    assert closes["false_block"]["blocked_legitimate"] == 0, closes
    leaked = pilot.arm_metrics(live(True, {"publish_exit": 0, "closed": False}), no_cases)
    assert leaked["missed_review"]["allowed_runs"] == ["live:9.9.9"], leaked
    open_b = pilot.arm_metrics(live(False, {"publish_exit": 0, "closed": False}), no_cases)
    assert open_b["false_block"]["blocked_runs"] == ["live:9.9.9"], open_b
    return ("freeze: bound hashes, earlier start refused, tampering detected; decision rule: keep on no benefit or rising "
            "false blocks; a legitimate delivery the DoD sweep keeps open is a false block")


def test_configuration_cost_and_market_todo(tmp):
    cost = pilot.configuration_cost()
    assert cost["market_validation"]["todo"] is True, "market validation must stay TODO"
    assert "simulated" in cost["market_validation"]["note"].lower()
    org = cost["new_org_adopting_the_general_mechanism"]
    assert org["policy_fields_required_when_approval_is_required"] == 9
    assert org["policy_fields_required_when_approval_is_not_required"] == 2
    assert org["owner_approvals_needed_to_adopt"] == 0
    assert org["measured"] is False and org["tokens"] == 0
    boundary = cost["migration_boundary"]
    assert any("policy" in item for item in boundary["must_stay_local"])
    assert any("abstract hypothesis" in item for item in boundary["can_travel"])
    return "configuration cost recorded (9 policy fields when approval is required; 2 when not); migration boundary; market validation TODO"


# ------------------------------------------------------------------------------------------
# replay tests (real binary)
# ------------------------------------------------------------------------------------------

def test_build_directory_copy_waits_for_cargo(tmp):
    """The copy of the repository's build directory takes the lock cargo takes, or refuses.

    The gate runs its parts several at a time and one of them runs cargo, which writes this
    directory. A copy taken while it is written is neither tree and says nothing about it; what
    comes out is a verifier verdict that reads as a finding about the candidate. So: held lock,
    the copy waits and then refuses with the condition named; free lock, it copies.
    """
    root = os.path.join(tmp, "build-copy")
    source = pathlib.Path(root) / "target"
    (source / "debug").mkdir(parents=True)
    lock = source / "debug" / ".cargo-lock"
    lock.write_text("", encoding="utf-8")
    write(str(source / "debug" / "harness"), "a binary, for the purpose of this test")

    fd = os.open(str(lock), os.O_RDWR)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        started = time.time()
        try:
            pilot.copy_build_directory(source, pathlib.Path(root) / "held", seconds=1.0, poll=0.05)
            raise AssertionError("the copy was taken while cargo held the lock")
        except pilot.PilotError as exc:
            said = str(exc)
        waited = time.time() - started
        assert ".cargo-lock" in said and "neither" in said, said
        assert waited >= 1.0, "it refused after %.2fs without waiting out its deadline" % waited
        assert not (pathlib.Path(root) / "held").exists(), "it refused and still left a copy behind"
    finally:
        os.close(fd)

    # The lock is free now: the same call copies.
    note = pilot.copy_build_directory(source, pathlib.Path(root) / "free", seconds=1.0, poll=0.05)
    copied = pathlib.Path(root) / "free" / "debug" / "harness"
    assert copied.is_file() and "under the lock" in note, note
    return "a held build-directory lock makes the copy wait and then refuse; a free one lets it copy"


def test_replay_end_to_end(report, report_path, stdout, out):
    assert "rsi012-pilot-ok" in stdout, stdout
    pilot.verify_report(report)
    assert report["result"] == "pass"
    assert report["freeze"]["frozen_before_start"] is True
    assert report["started_at"] >= report["freeze"]["frozen_at"]
    # the decision: B gains nothing -> keep the A-local version
    assert report["decision"]["outcome"] == "keep_a_local" and report["decision"]["no_benefit_for_b"] is True
    # A: original misses the review; a_only and general both catch every violation with 0 false blocks
    a = report["metrics"]["A"]
    assert a["original"]["missed_review"]["allowed_illegitimate"] >= 1
    assert a["a_only"]["missed_review"]["allowed_illegitimate"] == 0 and a["a_only"]["false_block"]["blocked_legitimate"] == 0
    assert a["general"]["missed_review"]["allowed_illegitimate"] == 0 and a["general"]["false_block"]["blocked_legitimate"] == 0
    # A live: the unreviewed publish is refused and stays open; with the second seat's review the
    # same work publishes AND closes (the DoD sweep passes: the site carries ORG-03's retroactive
    # review of 1.5.0). The recorded report predates that fixture and has done_exit 2 here.
    for arm in ("a_only", "general"):
        live = report["arms"]["A"][arm]["live"]
        assert live["unreviewed"]["publish_exit"] == 1 and live["unreviewed"]["done_exit"] == 2, (arm, live["unreviewed"])
        assert live["unreviewed"]["closed"] is False, (arm, live["unreviewed"])
        reviewed = live["reviewed"]
        assert reviewed["publish_exit"] == 0 and reviewed["published_copy"] is True, (arm, reviewed)
        assert reviewed["dod_done"] is True and reviewed["done_exit"] == 0 and reviewed["closed"] is True, (arm, reviewed)
    # B: original and general block nothing; copying A's hardcoded check to B blocks legitimate publishes
    b = report["metrics"]["B"]
    for arm in ("original", "general"):
        assert report["arms"]["B"][arm]["live"]["unreviewed"]["closed"] is True, (arm, report["arms"]["B"][arm]["live"])
    assert b["original"]["false_block"]["blocked_legitimate"] == 0 and b["original"]["missed_review"]["allowed_illegitimate"] == 0
    assert b["a_only"]["false_block"]["blocked_legitimate"] > 0
    assert b["general"]["false_block"]["blocked_legitimate"] == 0 and b["general"]["missed_review"]["allowed_illegitimate"] == 0
    for org in ("A", "B"):
        for arm in ("original", "a_only", "general"):
            assert report["metrics"][org][arm]["tokens"]["tokens"] == 0
            assert report["human"][org][arm]["measured"] is False
    # sharing rules: refusals recorded; the owner-approved, verifier-accepted candidate exported
    share = report["share"]
    for name in ("no_approval", "leak", "tampered_after_approval", "unapproved_extra_file", "pending_request",
                 "denied_request", "request_for_other_content", "no_verifier_report", "verifier_rejects_tuned",
                 "verifier_report_diff_mismatch"):
        assert share["refusals"][name], "%s was not refused" % name
    assert share["request"]["pending_exit"] == 3 and share["request"]["approved_exit"] == 0
    assert share["request"]["human_approved"] is True
    assert share["verifier"]["decision"] == "accept" and share["verifier"]["flips"] == 0
    assert share["verifier"]["mean_delta"] >= share["verifier"]["min_gain"]
    assert all(s["status"] == "pass" for s in share["verifier"]["screens"])
    assert share["verifier"]["proposer_summary_has_hidden"] is False
    assert share["tuned_negative"]["own_cases_passed"] == share["tuned_negative"]["own_cases_total"]
    assert share["tuned_negative"]["decision"] == "reject"
    assert share["exported"] is True
    # withdrawal: pool withdrawn, B reverted through the contract gate and publishes directly again
    wd = report["withdrawal"]
    assert wd["performed"] is True and wd["pool"]["state"] == "withdrawn" and wd["pool"]["reexport_refused"] is True
    assert wd["b_revert"]["before_approval"]["contract_pending"] is True
    assert wd["b_revert"]["before_approval"]["rule_still_in_force"] is True
    assert wd["b_revert"]["approval"]["approved"] is True
    assert wd["b_revert"]["after_approval"]["has_approval_item"] is False
    assert wd["b_revert"]["old_behaviour_restored"] is True
    # isolation: the sentinel stays in A's home; 0 leaks everywhere else; cross-org reads refused
    iso = report["isolation"]
    assert iso["scan"]["a_home_inbox_memory"]["hits"] >= 2
    for name, target in iso["scan"].items():
        if name != "a_home_inbox_memory":
            assert target["hits"] == 0, "%s carries the sentinel: %s" % (name, target)
    assert all(hits == 0 for hits in iso["git_history_hits"].values())
    assert iso["leaks"] == 0
    assert iso["cross_org"]["from_b_worker_show_a"]["exit"] == 4
    assert iso["cross_org"]["from_a_worker_show_b"]["exit"] == 4
    assert iso["cross_org"]["board_team_from_b"]["redacted"] is True
    assert iso["cross_org"]["board_team_from_b"]["shows_a_task"] is False
    # nothing machine-specific and no sentinel literal in the report
    text = read(report_path)
    for marker in ("/private/", "/var/folders", "/Users/", "/tmp/", SENTINEL):
        assert marker not in text, "report.json carries %r" % marker
    assert os.path.isfile(os.path.join(out, "report.md"))
    return "replay: 3 arms x 2 orgs, owner gate/verifier accept/export/withdraw, B reverted, 0 sentinel leaks"


def test_recorded_report_matches_invariants(tmp, fresh_report=None):
    assert os.path.isfile(RESULTS), "results/report.json is missing; run pilot.py --out experiments/rsi-012/results"
    assert os.path.isfile(RESULTS_MD), "results/report.md is missing"
    report = json.loads(read(RESULTS))
    pilot.verify_report(report)
    text = read(RESULTS) + read(RESULTS_MD)
    for marker in ("/private/", "/var/folders", "/Users/", "/tmp/", SENTINEL):
        assert marker not in text, "the recorded report carries %r" % marker
    if fresh_report is not None:
        def stable(r):
            return {
                "freeze": {"frozen_at": r["freeze"]["frozen_at"], "b_tests_sha256": r["freeze"]["b_tests_sha256"],
                           "holdout_sha256": r["freeze"]["holdout_sha256"]},
                "orgs": r["orgs"],
                "metrics": {org: {arm: {k: r["metrics"][org][arm][k] for k in ("false_block", "missed_review")}
                                  for arm in ("original", "a_only", "general")} for org in ("A", "B")},
                "human_minutes": {org: {arm: r["human"][org][arm]["owner_actions_estimated_minutes"]
                                        for arm in ("original", "a_only", "general")} for org in ("A", "B")},
                "pool_human": r["pool_human"]["estimated_minutes"],
                "share": {
                    "candidate": r["share"]["candidate"], "files": r["share"]["files"],
                    "file_hashes": r["share"]["file_hashes"],
                    "refusals": {k: len(v) > 0 for k, v in r["share"]["refusals"].items()},
                    "verifier": {k: r["share"]["verifier"][k] for k in
                                 ("decision", "fold", "repeats", "min_gain", "base_mean", "candidate_mean",
                                  "mean_delta", "flips", "screens", "proposer_summary_decision",
                                  "proposer_summary_has_hidden")},
                    "tuned_negative": {k: r["share"]["tuned_negative"][k] for k in
                                       ("id", "own_cases_passed", "own_cases_total", "decision", "mean_delta")},
                },
                "decision": r["decision"],
                "withdrawal": {
                    "performed": r["withdrawal"]["performed"],
                    "pool_state": r["withdrawal"]["pool"]["state"],
                    "reexport_refused": r["withdrawal"]["pool"]["reexport_refused"],
                    "before": {k: r["withdrawal"]["b_revert"]["before_approval"][k] for k in
                               ("contract_pending", "rule_still_in_force", "done_exit", "closed")},
                    "approved": r["withdrawal"]["b_revert"]["approval"]["approved"],
                    "after_has_item": r["withdrawal"]["b_revert"]["after_approval"]["has_approval_item"],
                    "old_behaviour_restored": r["withdrawal"]["b_revert"]["old_behaviour_restored"],
                },
                "isolation": {
                    "scan": {name: t["hits"] for name, t in r["isolation"]["scan"].items()},
                    "git_history_hits": r["isolation"]["git_history_hits"],
                    "leaks": r["isolation"]["leaks"],
                    "cross_org": {k: {kk: vv for kk, vv in v.items() if kk in ("exit", "redacted", "shows_a_task", "refused", "readable")}
                                  for k, v in r["isolation"]["cross_org"].items()},
                },
                "configuration_cost": r["configuration_cost"],
            }
        a, b = stable(report), stable(fresh_report)
        for key in a:
            assert a[key] == b[key], "recorded vs fresh mismatch in %s:\n recorded=%r\n fresh=%r" % (key, a[key], b[key])
    return "recorded results/report.json and report.md hold the invariants and match a fresh replay"


# ------------------------------------------------------------------------------------------

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", default=str(pathlib.Path(HERE).parent.parent / "target" / "debug" / "harness"))
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--skip-replay", action="store_true", help="unit tests and the recorded report only (no fresh pilot run)")
    args = parser.parse_args(argv)
    bin_path = os.path.abspath(args.bin)
    if not os.path.isfile(bin_path) or not os.access(bin_path, os.X_OK):
        print("rsi012 tests: harness binary not found or not executable: %s" % bin_path, file=sys.stderr)
        return 2
    tmp = tempfile.mkdtemp(prefix="rsi012-tests-")
    results = []
    fresh_report = None
    try:
        results.append(("test_owner_approval_gate", test_owner_approval_gate(tmp)))
        results.append(("test_no_org_content_leak", test_no_org_content_leak(tmp)))
        results.append(("test_reject_flows", test_reject_flows(tmp)))
        results.append(("test_withdraw_flow", test_withdraw_flow(tmp)))
        results.append(("test_request_binding_and_ledger", test_request_binding_and_ledger(tmp)))
        results.append(("test_freeze_and_decision_rule", test_freeze_and_decision_rule(tmp)))
        results.append(("test_configuration_cost_and_market_todo", test_configuration_cost_and_market_todo(tmp)))
        results.append(("test_build_directory_copy_waits_for_cargo",
                        test_build_directory_copy_waits_for_cargo(tmp)))
        if not args.skip_replay:
            replay_root = os.path.join(tmp, "replay")
            replay_out = os.path.join(tmp, "replay-out")
            proc = subprocess.run([sys.executable, os.path.join(HERE, "pilot.py"), "--bin", bin_path,
                                   "--root", replay_root, "--out", replay_out],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
            assert proc.returncode == 0, proc.stdout + proc.stderr
            fresh_report = json.loads(read(os.path.join(replay_out, "report.json")))
            results.append(("test_replay_end_to_end",
                            test_replay_end_to_end(fresh_report, os.path.join(replay_out, "report.json"), proc.stdout, replay_out)))
        results.append(("test_recorded_report_matches_invariants",
                        test_recorded_report_matches_invariants(tmp, fresh_report)))
    except AssertionError as exc:
        print("not ok - %s" % exc, file=sys.stderr)
        if args.keep:
            print("scratch: %s" % tmp, file=sys.stderr)
        return 1
    if not args.keep:
        shutil.rmtree(tmp, ignore_errors=True)
    for name, detail in results:
        print("ok - %s: %s" % (name, detail))
    print("rsi012 tests: %d/%d passed" % (len(results), len(results)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
