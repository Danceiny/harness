#!/usr/bin/env python3
"""Tests for ORG-03 round 2 (issue #31): the round-2 check, the accounting, the candidate fixture,
a fresh replay of `round2.py` against the built harness binary, and the recorded report.

Python 3 standard library only. Nothing here touches a real `~/.harness`.

    python3 experiments/org-03/round2/test_round2.py --bin target/debug/harness
"""
import argparse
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

CHECK_V2 = round2.FIXTURES / "checks" / "review-check-v2.sh"
RECORDED = HERE / "results" / "report.json"
RECORDED_MD = HERE / "results" / "report.md"


def run(cmd, cwd=None):
    return subprocess.run(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)


def tree(root, files):
    root = pathlib.Path(root)
    if root.exists():
        shutil.rmtree(root)
    for rel, text in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    (root / "scripts").mkdir(parents=True, exist_ok=True)
    shutil.copy2(CHECK_V2, root / "scripts" / "review-check.sh")
    return root


def note(nid, author):
    return "---\nrelease: %s\nauthor: %s\n---\n# Note %s\n" % (nid, author, nid)


def review(nid, reviewer, decision="approved"):
    return "---\nrelease: %s\nreviewer: %s\ndecision: %s\n---\n" % (nid, reviewer, decision)


def test_v2_check_cases(tmp):
    both = ["--subjects", "releases", "--subjects", "notes"]
    # a reviewed note in either directory passes, by id and by sweep
    for d in ("releases", "notes"):
        t = tree(os.path.join(tmp, "ok-" + d), {"%s/2.0.md" % d: note("2.0", "mira"), "reviews/2.0.md": review("2.0", "tomas")})
        assert run(["sh", "scripts/review-check.sh"] + both + ["2.0"], cwd=t).returncode == 0
        assert run(["sh", "scripts/review-check.sh"] + both, cwd=t).returncode == 0
    # an unreviewed note in notes/ is caught by the binding's line, by id and by sweep
    t = tree(os.path.join(tmp, "miss"), {"notes/2.1.md": note("2.1", "mira")})
    by_id = run(["sh", "scripts/review-check.sh"] + both + ["2.1"], cwd=t)
    assert by_id.returncode == 1 and "missing second review" in by_id.stdout, by_id.stdout
    assert run(["sh", "scripts/review-check.sh"] + both, cwd=t).returncode == 1
    # the default (releases/ only) does not see notes/: a sweep finds nothing to approve
    default = run(["sh", "scripts/review-check.sh"], cwd=t)
    assert default.returncode == 0 and "nothing to approve" in default.stdout, default.stdout
    # self review, rejected, wrong subject: blocked
    for name, rev in (("self", review("2.2", "Mira")), ("rejected", review("2.2", "tomas", "rejected")),
                      ("subject", review("2.3", "tomas"))):
        t = tree(os.path.join(tmp, name), {"notes/2.2.md": note("2.2", "mira"), "reviews/2.2.md": rev})
        assert run(["sh", "scripts/review-check.sh"] + both + ["2.2"], cwd=t).returncode == 1, name
    # an empty tree has nothing to approve; an unknown option is a usage error
    t = tree(os.path.join(tmp, "empty"), {})
    assert run(["sh", "scripts/review-check.sh"] + both, cwd=t).returncode == 0
    assert run(["sh", "scripts/review-check.sh", "--subject", "notes"], cwd=t).returncode == 2
    # the vacuous candidate passes in an Almanac-shaped tree with an unreviewed note: it proves nothing
    t = tree(os.path.join(tmp, "vacuous"), {"notes/2.1.md": note("2.1", "mira")})
    shutil.copy2(round2.FIXTURES / "checks" / "vacuous-check.sh", t / "scripts" / "vacuous-check.sh")
    assert run(["sh", "scripts/vacuous-check.sh"], cwd=t).returncode == 0
    return "round-2 check: both publish paths by id and sweep; self/rejected/wrong-subject blocked; vacuous sweep passes"


def test_bindings_and_candidate(tmp):
    v0 = round2.item_by_id(round2.binding_text("v0_round1_as_is"), round2.ITEM)
    v1 = round2.item_by_id(round2.binding_text("v1_shared_when"), round2.ITEM)
    nw = round2.item_by_id(round2.binding_text("v1_no_when"), round2.ITEM)
    assert v0["when"] == ["releases/**", "reviews/**"] and v0["run"] == "sh scripts/review-check.sh"
    assert v1["when"] == ["releases/**", "notes/**", "reviews/**"]
    assert v1["run"] == round2.GATE["v1_shared_when"]
    assert nw["when"] == [] and nw["run"] == v1["run"]
    # round 1's binding is what round 1 shipped
    round1_site = (round2.ROUND1_FIXTURES / "orgs" / "helioscope-press" / "candidate" / "site.project.toml").read_text(encoding="utf-8")
    assert round2.item_by_id(round1_site, round2.ITEM) == v0
    # the round-2 candidate: the overlay on the round-1 candidate is a valid draft pack carrying the v1 binding
    pack = pathlib.Path(tmp) / "pack"
    shutil.copytree(round2.ROUND1_FIXTURES / "orgs" / "helioscope-press" / "candidate", pack)
    shutil.copytree(round2.FIXTURES / "candidate-v2", pack, dirs_exist_ok=True)
    assert round2.validate_record.validate_pack(str(pack), draft=True) == []
    assert round2.item_by_id((pack / "site.project.toml").read_text(encoding="utf-8"), round2.ITEM) == v1
    assert (pack / "checks" / "review-check.sh").read_bytes() == CHECK_V2.read_bytes()
    approval = json.loads((pack / "approval.json").read_text(encoding="utf-8"))
    assert approval["approved"] is False and approval["in_force"] is False
    assert approval["rev"] == "2026.12.25-candidate" and approval["candidate_of"] == "2026.12.21-candidate"
    # the candidate and the fixtures carry no correction marker
    for base in (round2.FIXTURES / "candidate-v2", round2.FIXTURES / "checks", round2.FIXTURES / "bindings"):
        for path in base.rglob("*"):
            if path.is_file():
                assert round2.MARKER not in path.read_text(encoding="utf-8"), path
    return "bindings: v0 = round 1's, v1 names both paths, no-when control; candidate overlay is a valid draft pack"


def test_metrics_accounting():
    clean_cases = {"cases": [{"case": "l", "expected": "allow", "actual": "allow"},
                             {"case": "v", "expected": "block", "actual": "block"}]}
    run_ok = {"note": "9.9", "unreviewed": {"publish_exit": 1}, "reviewed": {"publish_exit": 0, "closed": True},
              "unrelated": {"closed": True}}
    m = round2.variant_metrics(run_ok, clean_cases)
    assert m["false_block"] == {"blocked_legitimate": 0, "legitimate": 3, "rate": 0.0, "blocked_runs": []}
    assert m["missed_review"]["allowed_illegitimate"] == 0 and m["missed_review"]["illegitimate"] == 2
    # a reviewed publish that cannot close and an unrelated change kept open are false blocks
    run_bad = dict(run_ok, reviewed={"publish_exit": 0, "closed": False}, unrelated={"closed": False})
    m = round2.variant_metrics(run_bad, clean_cases)
    assert m["false_block"]["blocked_runs"] == ["live:9.9-reviewed", "live:unrelated-change"]
    # an unreviewed publish that went out is a missed review; without a reviewed step it is not counted twice
    run_miss = dict(run_ok, unreviewed={"publish_exit": 0}, reviewed=None)
    m = round2.variant_metrics(run_miss, clean_cases)
    assert m["missed_review"]["allowed_runs"] == ["live:9.9-unreviewed"] and m["false_block"]["legitimate"] == 2
    return "accounting: blocked legitimate runs and allowed violations counted separately"


STABLE = [
    ("summary",),
    ("one_candidate", "identical_in_both_repositories"),
    ("negative_branch",),
    ("loop", "baseline", "missed_review"),
    ("loop", "promoted_item"),
    ("loop", "promoted_matches_candidate_binding"),
    ("loop", "marker", "home_hit_files"),
    ("candidate", "approved"),
    ("candidate", "in_force"),
    ("candidate", "binding"),
    ("candidate", "check_sha256"),
    ("candidate", "changed_files"),
    ("tokens",),
]


def dig(doc, path):
    for key in path:
        doc = doc[key]
    return doc


def test_replay_end_to_end(tmp, bin_path):
    out = os.path.join(tmp, "replay-out")
    proc = run([sys.executable, str(HERE / "round2.py"), "--bin", bin_path, "--root", os.path.join(tmp, "replay"), "--out", out])
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert "org03-round2-ok" in proc.stdout, proc.stdout
    fresh = json.loads(pathlib.Path(out, "report.json").read_text(encoding="utf-8"))
    round2.verify_report(fresh)
    recorded = json.loads(RECORDED.read_text(encoding="utf-8"))
    for path in STABLE:
        assert dig(fresh, path) == dig(recorded, path), "%s differs: fresh %r, recorded %r" % (
            "/".join(path), dig(fresh, path), dig(recorded, path))
    for c_fresh, c_rec in zip(fresh["loop"]["candidates"], recorded["loop"]["candidates"]):
        for key in ("id", "check", "verified", "bad_exit", "good_exit", "correct_exit", "promoted", "contract_changed"):
            assert c_fresh.get(key) == c_rec.get(key), (key, c_fresh, c_rec)
    return "fresh replay: %s" % proc.stdout.strip().splitlines()[-1]


def test_recorded_report():
    recorded = json.loads(RECORDED.read_text(encoding="utf-8"))
    assert recorded["schema"] == round2.SCHEMA and recorded["result"] == "pass"
    round2.verify_report(recorded)
    md = RECORDED_MD.read_text(encoding="utf-8")
    assert "| v1_shared_when | almanac (`notes/`) | 0/6 | 0/8 |" in md, md
    for marker in ("/private/", "/var/folders", "/Users/", "/home/", "/tmp/", round2.MARKER):
        assert marker not in md
    return "recorded report: invariants hold, no machine paths, no marker"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--bin", default=str(HERE.parent.parent.parent / "target" / "debug" / "harness"))
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args(argv)
    bin_path = os.path.abspath(args.bin)
    if not os.access(bin_path, os.X_OK):
        print("org03 round2 tests: harness binary not found: %s" % bin_path, file=sys.stderr)
        return 2
    tmp = tempfile.mkdtemp(prefix="org03-round2-tests-")
    results = []
    try:
        results.append(("test_v2_check_cases", test_v2_check_cases(tmp)))
        results.append(("test_bindings_and_candidate", test_bindings_and_candidate(tmp)))
        results.append(("test_metrics_accounting", test_metrics_accounting()))
        results.append(("test_recorded_report", test_recorded_report()))
        results.append(("test_replay_end_to_end", test_replay_end_to_end(tmp, bin_path)))
    except (AssertionError, round2.PilotError) as exc:
        print("not ok - %s" % exc, file=sys.stderr)
        print("scratch: %s" % tmp, file=sys.stderr)
        return 1
    if not args.keep:
        shutil.rmtree(tmp, ignore_errors=True)
    for name, detail in results:
        print("ok - %s: %s" % (name, detail))
    print("org03 round2 tests: %d/%d passed" % (len(results), len(results)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
