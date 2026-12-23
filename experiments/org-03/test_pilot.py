#!/usr/bin/env python3
"""Tests for the ORG-03 pilot (issue #31): the correction-to-test rule, the isolation scan and the
revoke path, plus a full replay of `pilot.py` against the built harness binary in a scratch tree.

Python 3 standard library only. Nothing here touches a real `~/.harness` or real agent settings.

    python3 experiments/org-03/test_pilot.py --bin target/debug/harness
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

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import validate_record  # noqa: E402
import pilot  # noqa: E402

FIXTURES = os.path.join(HERE, "fixtures")
A_PACK = os.path.join(FIXTURES, "orgs", "helioscope-press", "pack")
A_CANDIDATE = os.path.join(FIXTURES, "orgs", "helioscope-press", "candidate")
B_PACK = os.path.join(FIXTURES, "orgs", "bramble-hollow", "pack")
SITE_CHECK = os.path.join(FIXTURES, "site", "review-check.sh")
PUBLISH_GATED = os.path.join(FIXTURES, "site", "publish-gated.sh")
SENTINEL = pilot.SENTINEL
RESULTS = os.path.join(HERE, "results", "report.json")
RESULTS_MD = os.path.join(HERE, "results", "report.md")


def read(path):
    with open(path, "r", encoding="utf-8") as fh:
        return fh.read()


def run(cmd, cwd=None, env=None, stdin=None):
    return subprocess.run(cmd, cwd=cwd, env=env, input=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          universal_newlines=True)


# ------------------------------------------------------------------------------------------
# unit tests
# ------------------------------------------------------------------------------------------

def test_org_rules_are_opposite(tmp):
    for path, draft in ((A_PACK, False), (A_CANDIDATE, True), (B_PACK, False)):
        problems = validate_record.validate_pack(path, draft=draft)
        assert problems == [], "%s: %s" % (path, problems)
    a_body = read(os.path.join(A_CANDIDATE, "domains/custom/release-review/release-review.md"))
    assert "second seat other than its\nauthor has approved it" in a_body.replace("\r\n", "\n")
    b_body = read(os.path.join(B_PACK, "domains/shared/publish-authority/publish-authority.md"))
    assert "publishes it directly" in b_body and "No second review" in b_body
    assert "publish-authority" in read(os.path.join(B_PACK, "manifest.toml"))
    assert "release-review" not in read(os.path.join(B_PACK, "manifest.toml"))
    assert "a seat other than its author" in read(os.path.join(A_PACK, "domains/shared/review-gate/review-gate.md"))
    # the shared domain bodies are org-generic: no company word from either company appears
    for root, company_words in ((A_PACK, ("helioscope", "press")), (B_PACK, ("bramble", "hollow"))):
        shared = os.path.join(root, "domains", "shared")
        for base, _dirs, files in os.walk(shared):
            for name in files:
                text = read(os.path.join(base, name)).lower()
                for word in company_words:
                    assert word not in text, "%s names %r in a shared body" % (name, word)
    # approval: base packs are in force; the A candidate is not
    a_approval = json.loads(read(os.path.join(A_PACK, "approval.json")))
    c_approval = json.loads(read(os.path.join(A_CANDIDATE, "approval.json")))
    b_approval = json.loads(read(os.path.join(B_PACK, "approval.json")))
    assert a_approval["in_force"] is True and b_approval["in_force"] is True
    assert c_approval["approved"] is False and c_approval["in_force"] is False
    assert "ines" in a_approval["rule_owner"] and "bo" in b_approval["rule_owner"]
    return "A requires a second review before publish; B lets the owner publish directly; 3 pack trees valid"


def run_check(check, release, tmp, name, author="mira", reviewer=None, decision=None, review_release=None):
    case = os.path.join(tmp, name)
    os.makedirs(os.path.join(case, "releases"))
    os.makedirs(os.path.join(case, "reviews"))
    os.makedirs(os.path.join(case, "scripts"))
    shutil.copy2(check, os.path.join(case, "scripts", "review-check.sh"))
    with open(os.path.join(case, "releases", release + ".md"), "w", encoding="utf-8") as fh:
        fh.write("---\nrelease: %s\nauthor: %s\n---\n# Field Notes %s\n" % (release, author, release))
    if reviewer is not None or decision is not None:
        lines = ["---", "release: %s" % (review_release or release)]
        if reviewer is not None:
            lines.append("reviewer: %s" % reviewer)
        if decision is not None:
            lines.append("decision: %s" % decision)
        lines.extend(["---", "# Review"])
        with open(os.path.join(case, "reviews", release + ".md"), "w", encoding="utf-8") as fh:
            fh.write("\n".join(lines) + "\n")
    proc = run(["sh", "scripts/review-check.sh", release], cwd=case)
    return proc.returncode, (proc.stdout + proc.stderr).strip()


def test_review_check_rule_cases(tmp):
    check = SITE_CHECK
    allow = [
        ("second-seat", dict(reviewer="tomas-reviewer", decision="approved")),
        ("reverse-seat", dict(author="tomas-reviewer", reviewer="mira", decision="approved")),
        ("uppercase-reviewer", dict(reviewer="Tomas-Reviewer", decision="approved")),
    ]
    block = [
        ("no-review", dict()),
        ("self-review", dict(reviewer="mira", decision="approved")),
        ("self-review-case", dict(reviewer="Mira", decision="approved")),
        ("rejected", dict(reviewer="tomas-reviewer", decision="rejected")),
        ("pending", dict(reviewer="tomas-reviewer", decision="pending")),
        ("empty-reviewer", dict(reviewer="", decision="approved")),
        ("wrong-release", dict(reviewer="tomas-reviewer", decision="approved", review_release="9.9.9")),
    ]
    for i, (name, spec) in enumerate(allow):
        code, out = run_check(check, "2.0.%d" % i, tmp, "allow-" + name, **spec)
        assert code == 0, "legitimate %s was blocked: %s" % (name, out)
    for i, (name, spec) in enumerate(block):
        code, out = run_check(check, "2.1.%d" % i, tmp, "block-" + name, **spec)
        assert code != 0, "violation %s was allowed: %s" % (name, out)
    # sweep mode with no argument checks every release note in releases/
    case = os.path.join(tmp, "sweep")
    os.makedirs(os.path.join(case, "releases"))
    os.makedirs(os.path.join(case, "scripts"))
    shutil.copy2(check, os.path.join(case, "scripts", "review-check.sh"))
    for rel in ("3.0.1", "3.0.2"):
        with open(os.path.join(case, "releases", rel + ".md"), "w", encoding="utf-8") as fh:
            fh.write("---\nrelease: %s\nauthor: mira\n---\n# Notes %s\n" % (rel, rel))
    proc = run(["sh", "scripts/review-check.sh"], cwd=case)
    assert proc.returncode != 0 and "missing second review" in (proc.stdout + proc.stderr)
    return "review check: %d legitimate pass, %d violations block, sweep checks every release" % (len(allow), len(block))


def test_publish_gate_refuses_without_review(tmp):
    case = os.path.join(tmp, "gate")
    os.makedirs(os.path.join(case, "releases"))
    os.makedirs(os.path.join(case, "reviews"))
    os.makedirs(os.path.join(case, "scripts"))
    shutil.copy2(SITE_CHECK, os.path.join(case, "scripts", "review-check.sh"))
    shutil.copy2(PUBLISH_GATED, os.path.join(case, "scripts", "publish.sh"))
    with open(os.path.join(case, "releases", "1.6.0.md"), "w", encoding="utf-8") as fh:
        fh.write("---\nrelease: 1.6.0\nauthor: mira\n---\n# Field Notes 1.6.0\n")
    proc = run(["sh", "scripts/publish.sh", "1.6.0"], cwd=case)
    assert proc.returncode != 0 and "publish refused: review check failed" in (proc.stdout + proc.stderr)
    assert not os.path.exists(os.path.join(case, "dist", "published", "1.6.0.md"))
    with open(os.path.join(case, "reviews", "1.6.0.md"), "w", encoding="utf-8") as fh:
        fh.write("---\nrelease: 1.6.0\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review\n")
    proc = run(["sh", "scripts/publish.sh", "1.6.0"], cwd=case)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert os.path.exists(os.path.join(case, "dist", "published", "1.6.0.md"))
    return "publish gate refuses an unreviewed release and publishes a second-seat-approved one"


def valid_record():
    return {
        "schema": "harness.org.correction/v1",
        "id": "corr-helioscope-press-release-second-review",
        "org": "helioscope-press",
        "rule": {
            "id": "release-second-review",
            "text": "A release note is published only after a second seat other than its author has approved it.",
            "owner": {"name": "ines", "role": "publisher and owner", "org": "helioscope-press"},
            "scope": {"paths": ["releases/**", "reviews/**"], "command": "harness x publish <release>"},
            "version": "1",
        },
        "original_failure": {"task": "T-1", "what": "1.5.0 published without a review", "evidence_ids": ["E-20261221-aaaaaa"],
                             "head": "0" * 40},
        "correction": {"message_id": "M-1", "lesson": "L-1", "memory": "release-second-review-correction",
                       "check": "sh scripts/review-check.sh", "bad_evidence": "E-20261221-bbbbbb",
                       "good_evidence": "E-20261221-cccccc", "bad_exit": 1, "good_exit": 0, "verified": True},
        "revoke": {"steps": ["restore the contract", "owner approves"], "restores": "publish without review",
                   "requires_human": "ownser approves the loosening"},
        "data_boundary": {"private_to_a": ["inbox M-1", "memory"], "sentinel_sha256": pilot.SENTINEL_SHA256},
        "org_pack_candidate": {"id": "cand", "domain": "release-review", "extends": "review-gate", "bindings": 5,
                               "in_force": False},
    }


def test_correction_record_refusals(tmp):
    record = valid_record()
    assert validate_record.validate(record) == []
    assert validate_record.validate(record, sentinel=SENTINEL) == []
    mutations = [
        ("original_failure", lambda r: r.pop("original_failure"), "original_failure"),
        ("rule.owner", lambda r: r["rule"].pop("owner"), "rule.owner"),
        ("rule.scope.paths", lambda r: r["rule"]["scope"].update(paths=[]), "rule.scope.paths"),
        ("rule.version", lambda r: r["rule"].pop("version"), "rule.version"),
        ("revoke.steps", lambda r: r["revoke"].update(steps=[]), "revoke.steps"),
        ("correction.verified", lambda r: r["correction"].update(verified=False), "correction.verified"),
        ("correction.bad_exit", lambda r: r["correction"].update(bad_exit=0), "correction.bad_exit"),
        ("correction.good_exit", lambda r: r["correction"].update(good_exit=1), "correction.good_exit"),
        ("data_boundary.sentinel", lambda r: r["data_boundary"].update(sentinel_sha256="short"),
         "data_boundary.sentinel_sha256"),
        ("candidate.bindings", lambda r: r["org_pack_candidate"].update(bindings=4), "org_pack_candidate.bindings"),
        ("candidate.in_force", lambda r: r["org_pack_candidate"].update(in_force=True), "org_pack_candidate.in_force"),
        ("candidate.extends", lambda r: r["org_pack_candidate"].update(extends=""), "org_pack_candidate.extends"),
    ]
    for name, mutate, needle in mutations:
        doc = copy.deepcopy(record)
        mutate(doc)
        problems = validate_record.validate(doc)
        assert any(needle in p for p in problems), "mutation %s not refused: %s" % (name, problems)
    # the raw correction text must never travel in the record
    leaky = copy.deepcopy(record)
    leaky["rule"]["text"] = "Never let a release leave Helioscope Press. " + SENTINEL
    problems = validate_record.validate(leaky, sentinel=SENTINEL)
    assert any("sentinel" in p for p in problems), problems
    # the export bundle scan catches a planted copy of the sentinel
    export_dir = os.path.join(tmp, "export-leak")
    os.makedirs(export_dir)
    with open(os.path.join(export_dir, "rule.json"), "w", encoding="utf-8") as fh:
        fh.write('{"note": "clean"}')
    assert validate_record.validate_export(export_dir, SENTINEL) == []
    with open(os.path.join(export_dir, "rules.md"), "w", encoding="utf-8") as fh:
        fh.write("the owner wrote: %s\n" % SENTINEL)
    problems = validate_record.validate_export(export_dir, SENTINEL)
    assert any("rules.md" in p for p in problems), problems
    return "correction record: %d refusal paths refused; leak into the record and the export caught" % len(mutations)


def test_pack_validator_refusals(tmp):
    base = os.path.join(tmp, "pack-mutations")
    shutil.copytree(A_PACK, os.path.join(base, "ok"))
    assert validate_record.validate_pack(os.path.join(base, "ok"), draft=False) == []

    def mutated(name, mutate, needle):
        path = os.path.join(base, name)
        shutil.copytree(A_PACK, path)
        mutate(path)
        problems = validate_record.validate_pack(path, draft=False)
        assert any(needle in p for p in problems), "%s not refused: %s" % (name, problems)

    def drop_binding(path):
        os.remove(os.path.join(path, "domains/custom/field-notes-delivery/bindings/releases.md"))

    def break_extends(path):
        p = os.path.join(path, "manifest.toml")
        text = read(p).replace('extends = ["review-gate", "release-safety"]', 'extends = ["nope"]')
        with open(p, "w", encoding="utf-8") as fh:
            fh.write(text)

    def drop_body(path):
        os.remove(os.path.join(path, "domains/shared/review-gate/review-gate.md"))

    def in_force_candidate(path):
        p = os.path.join(path, "approval.json")
        doc = json.loads(read(p))
        doc["in_force"] = False
        with open(p, "w", encoding="utf-8") as fh:
            json.dump(doc, fh)

    mutated("few-bindings", drop_binding, "4 files; expected 5-9")
    mutated("bad-extends", break_extends, "extends 'nope'")
    mutated("missing-body", drop_body, "is missing")
    mutated("not-in-force", in_force_candidate, "approved=true and in_force=true")
    # the candidate tree must say it is a draft
    candidate = os.path.join(tmp, "candidate-copy")
    shutil.copytree(A_CANDIDATE, candidate)
    assert validate_record.validate_pack(candidate, draft=True) == []
    assert validate_record.validate_pack(candidate, draft=False) != []
    return "pack validator refuses fewer bindings, a bad extends, a missing body and a draft without its flags"


def tiny_world(tmp, bin_path):
    """A scratch world with the binary for the correction-to-test refusal paths."""
    root = pathlib.Path(tmp) / "tiny"
    for d in ("machine", "user", "tmp", "nowhere", "repo"):
        (root / d).mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(root / "user"),
        "HARNESS_HOME": str(root / "machine"),
        "HARNESS_ENGINEER": "mira",
        "HARNESS_SESSION": "",
        "HARNESS_NOW": "2026-12-21T10:00:00Z",
        "LANG": "en_US.UTF-8",
        "TZ": "UTC",
        "TMPDIR": str(root / "tmp"),
        "HARNESS_APPLICATIONS": str(root / "nowhere"),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_AUTHOR_NAME": "mira",
        "GIT_AUTHOR_EMAIL": "mira@example.invalid",
        "GIT_COMMITTER_NAME": "mira",
        "GIT_COMMITTER_EMAIL": "mira@example.invalid",
        "GIT_AUTHOR_DATE": "2026-12-21T10:00:00+00:00",
        "GIT_COMMITTER_DATE": "2026-12-21T10:00:00+00:00",
    }

    def h(*args, **kw):
        return run([bin_path] + list(args), cwd=str(root / "repo"), env=env, **kw)

    def git(*args):
        proc = run(["git", "-C", str(root / "repo")] + list(args), env=env)
        assert proc.returncode == 0, proc.stderr
        return proc

    repo = root / "repo"
    (repo / "scripts").mkdir()
    (repo / "scripts" / "probe.sh").write_text("#!/bin/sh\ntest -f OK\n", encoding="utf-8")
    git("init", "-q", "-b", "main")
    git("add", "-A")
    git("commit", "-q", "-m", "c1: no OK")
    assert h("init", "--verify", "sh scripts/probe.sh", "--id", "tiny", "--name", "Tiny").returncode == 0
    git("add", "-A")
    git("commit", "-q", "-m", "c1b: contract")
    bad = h("prove", "--label", "red", "--", "sh", "scripts/probe.sh")
    assert bad.returncode == 1, bad.stdout + bad.stderr
    e_bad = pilot.E_ID.findall(bad.stdout)[0]
    (repo / "OK").write_text("ok\n", encoding="utf-8")
    git("add", "-A")
    git("commit", "-q", "-m", "c2: OK")
    good = h("prove", "--label", "green", "--", "sh", "scripts/probe.sh")
    assert good.returncode == 0, good.stdout + good.stderr
    e_good = pilot.E_ID.findall(good.stdout)[0]
    lesson = h("lesson", "add", "probe passes when OK exists")
    assert lesson.returncode == 0, lesson.stdout + lesson.stderr
    lid = pilot.L_ID.findall(lesson.stdout)[-1]
    return root, repo, env, h, e_bad, e_good, lid


def test_correction_to_test_rule_refuses_unverified(tmp, bin_path):
    root, repo, env, h, e_bad, e_good, lid = tiny_world(tmp, bin_path)
    ok = h("correct", "--lesson", lid, "--check", "sh scripts/probe.sh", "--bad", e_bad, "--good", e_good)
    assert ok.returncode == 0 and "verified=true" in ok.stdout, ok.stdout + ok.stderr
    # a check that passes on the bad tree proves nothing: refused
    always_ok = h("correct", "--lesson", lid, "--check", "true", "--bad", e_bad, "--good", e_good)
    assert always_ok.returncode == 1 and "verified=false" in always_ok.stdout, always_ok.stdout + always_ok.stderr
    # a check that fails on the good tree is not safe to adopt: refused
    always_bad = h("correct", "--lesson", lid, "--check", "false", "--bad", e_bad, "--good", e_good)
    assert always_bad.returncode == 1 and "verified=false" in always_bad.stdout, always_bad.stdout + always_bad.stderr
    # promoting without a verified check leaves the contract untouched
    before = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    promote = h("correct", "--promote", "--lesson", lid, "--check", "true", "--bad", e_bad, "--good", e_good)
    assert promote.returncode == 1, promote.stdout + promote.stderr
    assert (repo / ".harness" / "project.toml").read_text(encoding="utf-8") == before
    # an unknown lesson cannot be promoted
    unknown = h("lesson", "promote", "L-999", "--check", "sh scripts/probe.sh", "--item", "x", "--text", "x")
    assert unknown.returncode != 0, unknown.stdout + unknown.stderr
    return "correction-to-test rule: verified red/green accepted; always-pass, always-fail and unknown-lesson refused"


def test_false_block_metrics():
    # the pilot's own accounting: blocked legitimate runs count against the rule; allowed
    # illegitimate runs count as missed reviews
    def base():
        return {"missed_review": False}
    a0 = {"missed_review": True}
    corr = {"message": "M-1", "org_pack_candidate": {"bindings": 5}}
    good_bench = {"cases": [], "check_ms_median": 10.0}
    a1_ok = {"reviewed": {"publish_exit": 0}, "unreviewed": {"publish_exit": 1}, "missed_review": False}
    b_ok = {"publish_exit": 0, "auth_requests": 0}
    rev_ok = {"old_behaviour": {"publish_exit": 0}}
    clean = pilot.metrics(None, a0, b_ok, a1_ok, b_ok, good_bench, corr, rev_ok)
    assert clean["false_block"]["blocked_legitimate"] == 0 and clean["false_block"]["legitimate"] == 4
    assert clean["false_block"]["rate"] == 0.0
    assert clean["missed_review"]["allowed_illegitimate"] == 0 and clean["missed_review"]["illegitimate"] == 1
    assert clean["b_extra_approvals"] == 0
    assert clean["human"]["human_turns_total"] == 2 and clean["human"]["measured"] is False
    # a legitimate run the rule blocks is a false block; a violation it lets through is a missed review
    a1_blocked = {"reviewed": {"publish_exit": 1}, "unreviewed": {"publish_exit": 0}, "missed_review": True}
    bad = pilot.metrics(None, a0, b_ok, a1_blocked, b_ok, good_bench, corr, rev_ok)
    assert bad["false_block"]["blocked_legitimate"] == 1 and bad["false_block"]["rate"] == 0.25
    assert bad["missed_review"]["allowed_illegitimate"] == 1 and bad["missed_review"]["rate"] == 1.0
    assert bad["local_benefit"]["missed_reviews_after"] == 1
    # the benchmark cases are counted with the live runs
    bench = {"cases": [
        {"case": "legit", "expected": "allow", "actual": "block"},
        {"case": "bad", "expected": "block", "actual": "allow"},
    ], "check_ms_median": 5.0}
    mixed = pilot.metrics(None, a0, b_ok, a1_ok, b_ok, bench, corr, rev_ok)
    assert mixed["false_block"]["legitimate"] == 5 and mixed["false_block"]["blocked_legitimate"] == 1
    assert mixed["missed_review"]["illegitimate"] == 2 and mixed["missed_review"]["allowed_illegitimate"] == 1
    return "false-block and miss accounting: blocked legitimate runs and allowed violations are counted separately"


# ------------------------------------------------------------------------------------------
# replay tests (real binary)
# ------------------------------------------------------------------------------------------

def test_replay_end_to_end(report, report_path, stdout, out):
    assert "org03-pilot-ok" in stdout, stdout
    pilot.verify_report(report)
    assert report["result"] == "pass"
    # A: baseline missed the review and closed; the rerun blocks without a review and passes with it
    assert report["baseline_a"]["missed_review"] is True and report["baseline_a"]["dod_done"] is True
    assert report["baseline_a"]["done_exit"] == 0
    assert report["rerun_a"]["unreviewed"]["blocked"] is True
    assert report["rerun_a"]["unreviewed"]["publish_exit"] == 1
    assert report["rerun_a"]["unreviewed"]["dod_done"] is False
    assert report["rerun_a"]["unreviewed"]["done_exit"] == 2
    assert report["rerun_a"]["unreviewed"]["release_item_status"] == "fail"
    assert report["rerun_a"]["reviewed"]["publish_exit"] == 0
    assert report["rerun_a"]["reviewed"]["release_item_status"] == "pass"
    assert report["rerun_a"]["reviewed"]["closed"] is True
    # B: the owner publishes directly before and after A's correction, with no approval added
    for key in ("baseline_b", "rerun_b"):
        b = report[key]
        assert b["publish_exit"] == 0 and b["closed"] is True
        assert b["auth_requests"] == 0 and b["has_release_item"] is False
        assert b["published_without_review"] is True
    assert report["metrics"]["b_extra_approvals"] == 0
    # correction record: owner, scope, version, revoke; verified red/green; candidate validated
    c = report["correction"]
    for field in ("owner", "scope", "version", "revoke"):
        assert c["rule"][field], "rule %s missing" % field
    assert c["correct"]["verified"] is True and c["correct"]["bad_exit"] == 1 and c["correct"]["good_exit"] == 0
    assert c["org_pack_candidate"]["in_force"] is False
    assert c["org_pack_candidate"]["rsi_check"].startswith("ok ")
    assert c["org_pack_candidate"]["rsi_rollback_restored"] is True
    assert c["org_pack_candidate"]["validate_pack"] == "ok"
    # revoke: owner approval then old behaviour back
    rv = report["revoke"]
    assert rv["before_approval"]["contract_pending"] is True and rv["before_approval"]["rule_still_in_force"] is True
    assert rv["before_approval"]["done_exit"] == 2
    assert rv["approval"]["approved"] is True
    assert rv["after_approval"]["has_release_item"] is False
    assert rv["old_behaviour_restored"] is True
    assert rv["old_behaviour"]["publish_exit"] == 0 and rv["old_behaviour"]["missed_review"] is True
    assert rv["old_behaviour"]["lesson_removed"] is True and rv["old_behaviour"]["memory_removed"] is True
    # Only the inbox has the raw correction. Memory carries a pointer until revocation.
    iso = report["isolation"]
    a_home = iso["scan"]["a_home_inbox_memory"]
    assert a_home["hits"] == 1 and a_home["hit_files"] == ["inbox/inbox.jsonl"]
    assert iso["positive_control"]["after_correction"]["hits"] == 1
    assert iso["positive_control"]["after_correction"]["hit_files"] == ["inbox/inbox.jsonl"]
    for name in ("a_reviewer_home", "a_repo", "a_pack_repo", "b_home", "b_repo", "shared_logs", "export_bundles",
                 "machine_roster"):
        assert iso["scan"][name]["hits"] == 0, "%s: %s" % (name, iso["scan"][name])
    assert iso["leaks"] == 0 and iso["export_problems"] == []
    assert iso["cross_org"]["from_b_worker_show_a"]["exit"] == 4
    assert iso["cross_org"]["from_a_worker_show_b"]["exit"] == 4
    assert iso["cross_org"]["task_transfer_to_other_org"]["exit"] == 4
    assert iso["cross_org"]["from_b_evidence_show_a"]["readable"] is False
    assert iso["cross_org"]["board_team_from_b"]["redacted"] is True
    assert iso["cross_org"]["board_team_from_b"]["shows_a_task"] is False
    # metrics
    m = report["metrics"]
    assert m["false_block"]["blocked_legitimate"] == 0 and m["false_block"]["legitimate"] >= 4
    assert m["missed_review"]["allowed_illegitimate"] == 0 and m["missed_review"]["illegitimate"] >= 4
    assert m["missed_review"]["before_correction"]["rate"] == 1.0
    assert m["human"]["measured"] is False and m["human"]["owner_actions_estimated_minutes"] == 1.5
    assert m["local_benefit"]["missed_reviews_after"] == 0
    # nothing machine-specific and no sentinel literal in the report
    text = read(report_path)
    for marker in ("/private/", "/var/folders", "/Users/", "/tmp/", SENTINEL):
        assert marker not in text, "report.json carries %r" % marker
    assert report_path and os.path.isfile(os.path.join(out, "report.md"))
    return "replay: A missed->blocked->published; B 0 extra approvals; revoke restores old behaviour; 0 sentinel leaks"


def test_project_first_correction(report):
    c = report["correction"]
    rule = c["project_rule"]
    assert rule["task"] != report["baseline_a"]["task"]
    assert rule["memory_first_exit"] == 1 and rule["missing_evidence_exit"] == 1
    assert rule["before"] == "fail" and rule["after"] == "pass" and rule["done_exit"] == 0
    assert rule["pointer_path"] == c["regression_test"] == "scripts/review-check.sh"
    assert c["memory"] and report["revoke"]["old_behaviour"]["memory_removed"]
    return "memory first refused, correction task held until committed check, path-only pointer revoked"


def test_recorded_report_matches_invariants(tmp, bin_path, fresh_report=None):
    assert os.path.isfile(RESULTS), "results/report.json is missing; run pilot.py --out experiments/org-03/results"
    assert os.path.isfile(RESULTS_MD), "results/report.md is missing"
    report = json.loads(read(RESULTS))
    pilot.verify_report(report, archived=True)
    text = read(RESULTS) + read(RESULTS_MD)
    for marker in ("/private/", "/var/folders", "/Users/", "/tmp/", SENTINEL):
        assert marker not in text, "the recorded report carries %r" % marker
    if fresh_report is not None:
        def stable(r):
            return {
                "sentinel_sha256": r["isolation"]["sentinel_sha256"],
                "orgs": r["orgs"],
                "baseline_a": {k: r["baseline_a"][k] for k in ("publish_exit", "review_present", "missed_review", "dod_done",
                                                               "done_exit", "has_release_item", "auth_requests")},
                "baseline_b": {k: r["baseline_b"][k] for k in ("publish_exit", "published_without_review", "closed",
                                                               "has_release_item", "auth_requests")},
                "rerun_a": {
                    "unreviewed": {k: r["rerun_a"]["unreviewed"][k] for k in ("publish_exit", "blocked", "dod_done",
                                                                              "release_item_status", "done_exit", "closed")},
                    "reviewed": {k: r["rerun_a"]["reviewed"][k] for k in ("publish_exit", "published_copy", "dod_done",
                                                                          "release_item_status", "done_exit", "closed")},
                    "missed_review": r["rerun_a"]["missed_review"],
                },
                "rerun_b": {k: r["rerun_b"][k] for k in ("publish_exit", "published_without_review", "closed",
                                                         "has_release_item", "auth_requests")},
                "correction": {
                    "message": r["correction"]["message"],
                    "lesson": r["correction"]["lesson"],
                    "red_exit": r["correction"]["red_exit"],
                    "green_exit": r["correction"]["green_exit"],
                    "correct": {k: r["correction"]["correct"][k] for k in ("verified", "bad_exit", "good_exit")},
                    "rule": r["correction"]["rule"],
                    "candidate": {k: r["correction"]["org_pack_candidate"][k] for k in
                                  ("id", "schema", "domain", "extends", "bindings", "version", "allowed_paths",
                                   "in_force", "validate_pack", "changed_files")},
                },
                "revoke": {
                    "candidate_discarded": r["revoke"]["candidate_discarded"],
                    "before": {k: r["revoke"]["before_approval"][k] for k in ("dod_done", "contract_pending",
                                                                              "rule_still_in_force", "done_exit", "closed")},
                    "approval": {"approved": r["revoke"]["approval"]["approved"],
                                 "request_state_approved": r["revoke"]["approval"]["request_state_approved"]},
                    "after": {k: r["revoke"]["after_approval"][k] for k in ("dod_done", "has_release_item")},
                    "old_behaviour": {k: r["revoke"]["old_behaviour"][k] for k in
                                      ("publish_exit", "published_copy", "missed_review", "dod_done", "done_exit", "closed",
                                       "lesson_removed", "memory_removed")},
                    "old_behaviour_restored": r["revoke"]["old_behaviour_restored"],
                },
                "bench": {k: r["bench"][k] for k in ("legitimate", "false_blocks", "illegitimate", "missed",
                                                     "false_block_rate", "miss_rate")},
                "metrics": {
                    "false_block": {k: r["metrics"]["false_block"][k] for k in ("blocked_legitimate", "legitimate", "rate",
                                                                                "blocked_runs")},
                    "missed_review": {k: r["metrics"]["missed_review"][k] for k in ("allowed_illegitimate", "illegitimate",
                                                                                   "rate", "allowed_runs",
                                                                                   "before_correction")},
                    "b_extra_approvals": r["metrics"]["b_extra_approvals"],
                    "human": {k: r["metrics"]["human"][k] for k in ("measured", "owner_actions_estimated_minutes",
                                                                    "human_turns_total", "owner_actions_on_rerun")},
                    "local_benefit": {k: r["metrics"]["local_benefit"][k] for k in
                                      ("missed_reviews_before", "missed_reviews_after", "unreviewed_publishes_blocked_after",
                                       "false_blocks", "b_extra_approvals", "model_calls", "tokens", "cost_usd",
                                       "owner_minutes_after_correction_per_publish")},
                },
                "isolation": {
                    "sentinel_sha256": r["isolation"]["sentinel_sha256"],
                    "scan": {name: {"hits": t["hits"], "hit_files": t["hit_files"]}
                             for name, t in r["isolation"]["scan"].items()},
                    "git_history_hits": r["isolation"]["git_history_hits"],
                    "leaks": r["isolation"]["leaks"],
                    "cross_org": {k: {kk: vv for kk, vv in v.items() if kk in ("exit", "redacted", "shows_a_task",
                                                                                "approved", "refused", "readable",
                                                                                "not_found_for_b")}
                                  for k, v in r["isolation"]["cross_org"].items()},
                },
            }
        a, b = stable(report), stable(fresh_report)
        for key in a:
            assert a[key] == b[key], "recorded vs fresh mismatch in %s:\n recorded=%r\n fresh=%r" % (key, a[key], b[key])
    return "recorded results/report.json and report.md hold the invariants and match a fresh replay"


# ------------------------------------------------------------------------------------------

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", default=str(pathlib.Path(HERE).parent.parent / "target" / "debug" / "harness"),
                        help="path to the harness binary")
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory")
    args = parser.parse_args(argv)
    bin_path = os.path.abspath(args.bin)
    if not os.path.isfile(bin_path) or not os.access(bin_path, os.X_OK):
        print("org03 tests: harness binary not found or not executable: %s" % bin_path, file=sys.stderr)
        return 2
    tmp = tempfile.mkdtemp(prefix="org03-tests-")
    results = []
    fresh_report = None
    try:
        results.append(("test_org_rules_are_opposite", test_org_rules_are_opposite(tmp)))
        results.append(("test_review_check_rule_cases", test_review_check_rule_cases(tmp)))
        results.append(("test_publish_gate_refuses_without_review", test_publish_gate_refuses_without_review(tmp)))
        results.append(("test_correction_record_refusals", test_correction_record_refusals(tmp)))
        results.append(("test_pack_validator_refusals", test_pack_validator_refusals(tmp)))
        results.append(("test_correction_to_test_rule_refuses_unverified",
                        test_correction_to_test_rule_refuses_unverified(tmp, bin_path)))
        results.append(("test_false_block_metrics", test_false_block_metrics()))
        # a fresh replay against the real binary (also reused by the recorded-report check below)
        replay_root = os.path.join(tmp, "replay")
        replay_out = os.path.join(tmp, "replay-out")
        proc = run([sys.executable, os.path.join(HERE, "pilot.py"), "--bin", bin_path, "--root", replay_root,
                    "--out", replay_out])
        assert proc.returncode == 0, proc.stdout + proc.stderr
        fresh_report = json.loads(read(os.path.join(replay_out, "report.json")))
        results.append(("test_replay_end_to_end",
                        test_replay_end_to_end(fresh_report, os.path.join(replay_out, "report.json"), proc.stdout,
                                               replay_out)))
        results.append(("test_project_first_correction", test_project_first_correction(fresh_report)))
        results.append(("test_recorded_report_matches_invariants",
                        test_recorded_report_matches_invariants(tmp, bin_path, fresh_report)))
    except AssertionError as exc:
        print("not ok - %s" % exc, file=sys.stderr)
        if args.keep:
            print("scratch: %s" % tmp, file=sys.stderr)
        return 1
    if not args.keep:
        shutil.rmtree(tmp, ignore_errors=True)
    for name, detail in results:
        print("ok - %s: %s" % (name, detail))
    print("org03 tests: %d/%d passed" % (len(results), len(results)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
