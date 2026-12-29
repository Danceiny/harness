#!/usr/bin/env python3
"""RSI-012 round 2 (issue #32): extend the approval policy schema, then ask the verifier.

Round 1 found that its policy schema could not express two named approvers or approval by role.
Round 2 extends it (`harness.approval-gap.policy/v2`: approvals_required, required_approvers,
required_roles, roles) in `shared/approval-gap.py`, which still reads v1 policies as v1 did, and
measures it offline with synthetic organizations through the real harness binary:

  A  Helioscope Press  one second seat (v1 policy, unchanged)
  B  Bramble Hollow    owner publishes directly (requires_approval false, unchanged)
  C  Cinder Quay       new, synthetic: two different seats other than the author, one holding the
                       editor role and one the legal role

B's tests are round 1's frozen cases; C's cases and the verifier's holdout were frozen in
`freeze/FREEZE.json` before this comparison. Four arms per organization: original (no check),
a_only (A's ORG-03 test as-is), general_v1 (round 1's checker + the best v1 policy), general_v2.
Then the independent verifier (`harness rsi reverify`) compares round 1's checker (base) with v2
(candidate) on the frozen holdout, and a sample-tuned v2 that hardcodes C's rule. Missed reviews,
false blocks, tokens (0, scripted) and estimated human minutes are reported per arm.

    python3 experiments/rsi-012/round2/round2.py --bin target/debug/harness [--out DIR]

Writes only under --root / --out; never touches the real ~/.harness. Nothing is exported.
"""
import argparse
import copy
import datetime
import hashlib
import importlib.util
import json
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
RSI012 = HERE.parent
REPO = RSI012.parent.parent
ORG03 = REPO / "experiments" / "org-03"
ORG03_R2 = ORG03 / "round2"
sys.path.insert(0, str(ORG03))
import pilot as org03  # noqa: E402  (ORG-03's scratch world, env and harness helpers)
sys.path.insert(0, str(RSI012))
import share_gate  # noqa: E402
sys.path.insert(0, str(HERE))
import freeze_round2  # noqa: E402

_spec = importlib.util.spec_from_file_location("rsi012_round1", str(RSI012 / "pilot.py"))
r1 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(r1)  # round 1: seed_repo, cargo_binary, rustup_env, copy_build_directory
from side_by_side import for_each  # noqa: E402

SCHEMA = "harness.rsi012.round2.report/v1"
E_ID = org03.E_ID
ARMS = ["original", "a_only", "general_v1", "general_v2"]
ORGS = {
    "A": {"org": "helioscope-press", "author": "mira", "project": "field-notes-r2", "name": "Field Notes",
          "dir": "releases", "approvals": "reviews", "cases": RSI012 / "cases" / "a-cases.json",
          "policy_v1": RSI012 / "policies" / "helioscope-press.json", "policy_v2": RSI012 / "policies" / "helioscope-press.json",
          "requires_approval": True, "release": "1.9.0"},
    "B": {"org": "bramble-hollow", "author": "bo", "project": "hollow-notes-r2", "name": "Hollow Notes",
          "dir": "releases", "approvals": "reviews", "cases": RSI012 / "cases" / "b-cases.json",
          "policy_v1": RSI012 / "policies" / "bramble-hollow.json", "policy_v2": RSI012 / "policies" / "bramble-hollow.json",
          "requires_approval": False, "release": "2.1.0"},
    "C": {"org": "cinder-quay", "author": "quill", "project": "quay-bulletins", "name": "Quay Bulletin",
          "dir": "bulletins", "approvals": "signoffs", "cases": HERE / "cases" / "c-cases.json",
          "policy_v1": HERE / "policies" / "cinder-quay-v1.json", "policy_v2": HERE / "policies" / "cinder-quay.json",
          "requires_approval": True, "release": "7.20"},
}
C_SEATS = {"quill": "author", "rhea": "editor", "sol": "legal"}
SHARED_ITEMS = ["approval-gap.py", "hypothesis.json", "policy.example.json", "synthetic-cases.json", "synthetic-tests.py"]
C_WORDS = ["cinder", "quay", "bulletin", "signoff", "quill", "rhea", "vera", "uma", "tarn", "sol", "editor", "legal"]


class PilotError(Exception):
    pass


class World(org03.World):
    def org_of(self, engineer):
        if engineer in C_SEATS:
            return "cinder-quay"
        if engineer in ("pool-owner", "holdout-verifier"):
            return "shared-pool"
        return super().org_of(engineer)


def sha256_file(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def read_json(path):
    return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))


def setup(w):
    org03.setup(w)
    w.run("pool-owner", ["engineer", "add", "pool-owner", "--id", "pool-owner", "--name", "Pool Owner", "--role", "owner"],
          cwd=w.root, verb="engineer add", expect=0)
    for name, role in (("quill", "author"), ("rhea", "editor"), ("sol", "legal")):
        w.run(name, ["engineer", "add", name, "--id", name, "--name", name.capitalize(), "--role", role],
              cwd=w.root, verb="engineer add", expect=0)
        org03.patch_engineer(w, name)
        w.run(name, ["worker", "init", "--org", "cinder-quay", "--owner", name], cwd=w.root, verb="worker init", expect=0)


# ------------------------------------------------------------------------------------------
# arms: what each installs
# ------------------------------------------------------------------------------------------

def checker_for(arm):
    if arm == "general_v1":
        return RSI012 / "shared" / "approval-gap.py"
    if arm == "general_v2":
        return HERE / "shared" / "approval-gap.py"
    return None


def policy_for(key, arm):
    return ORGS[key]["policy_v1"] if arm == "general_v1" else ORGS[key]["policy_v2"]


def gate_line(arm):
    if arm == "a_only":
        return "sh scripts/review-check.sh"
    if arm.startswith("general"):
        return "sh scripts/approval-gate.sh"
    return ""


def contract(key, arm):
    o = ORGS[key]
    text = ('[project]\nid = "%s-%s"\nname = "%s"\n\n[gates]\nverify = "sh scripts/verify.sh"\n\n'
            '[tools.publish]\nrun = "sh scripts/publish.sh --subjects %s"\nabout = "Publish one note from %s/"\n'
            % (o["project"], arm.replace("_", "-"), o["name"], o["dir"], o["dir"]))
    if arm == "a_only":
        text += ('\n[[dod.item]]\nid = "release-second-review"\n'
                 'text = "Every release note has a second-seat approval in reviews/<release>.md"\n'
                 'run = "sh scripts/review-check.sh"\nwhen = ["releases/**", "reviews/**"]\n')
    elif arm.startswith("general"):
        text += ('\n[[dod.item]]\nid = "approval-gap"\ntext = "No approval gap under the local policy"\n'
                 'run = "python3 scripts/approval-gap.py --policy scripts/policy.json"\n'
                 'when = ["%s/**", "%s/**"]\n' % (o["dir"], o["approvals"]))
    return text


def make_site(w, key, arm):
    o = ORGS[key]
    w.site_count = getattr(w, "site_count", 0) + 1
    w.now = "2026-12-25T%02d:%02d:00Z" % (12 + w.site_count // 60, w.site_count % 60)
    w.git_date = w.now.replace("Z", "+00:00")
    repo = w.root / "arms" / key / arm / "repo"
    if repo.exists():
        shutil.rmtree(repo)
    (repo / o["dir"]).mkdir(parents=True)
    (repo / "scripts").mkdir()
    author = o["author"]
    first = {"A": "1.5.0", "B": "1.5.0", "C": "7.0"}[key]
    (repo / o["dir"] / ("%s.md" % first)).write_text(
        "---\nrelease: %s\nbulletin: %s\nauthor: %s\n---\n# %s %s\n\n- The first note.\n" % (first, first, author, o["name"], first),
        encoding="utf-8")
    # the first note carries the approvals its organization's rule asks for, so every sweep starts green
    if key == "A":
        (repo / "reviews").mkdir()
        (repo / "reviews" / "1.5.0.md").write_text(
            "---\nrelease: 1.5.0\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review of 1.5.0\n", encoding="utf-8")
    if key == "C":
        (repo / "signoffs").mkdir()
        (repo / "signoffs" / "7.0.md").write_text("---\nbulletin: 7.0\nsigner: rhea\nverdict: approved\n---\n", encoding="utf-8")
        (repo / "signoffs" / "7.0.sol.md").write_text("---\nbulletin: 7.0\nsigner: sol\nverdict: approved\n---\n", encoding="utf-8")
    shutil.copy2(HERE / "arms" / "verify.sh", repo / "scripts" / "verify.sh")
    shutil.copy2(ORG03_R2 / "fixtures" / "site" / "publish.sh", repo / "scripts" / "publish.sh")
    (repo / ".gitignore").write_text("dist/\n", encoding="utf-8")
    w.git(repo, ["init", "-q", "-b", "main"])
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: %s %s and its approvals" % (o["name"], first)], engineer=author)
    w.run(author, ["init", "--verify", "sh scripts/verify.sh", "--id", "%s-%s" % (o["project"], arm.replace("_", "-")),
                   "--name", o["name"]], cwd=repo, verb="init", expect=0)
    (repo / ".harness" / "project.toml").write_text(contract(key, "original"), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: contract"], engineer=author)
    if arm != "original":
        if arm == "a_only":
            shutil.copy2(ORG03 / "fixtures" / "site" / "review-check.sh", repo / "scripts" / "review-check.sh")
        else:
            shutil.copy2(checker_for(arm), repo / "scripts" / "approval-gap.py")
            shutil.copy2(policy_for(key, arm), repo / "scripts" / "policy.json")
            shutil.copy2(HERE / "arms" / "approval-gate.sh", repo / "scripts" / "approval-gate.sh")
        (repo / "scripts" / "publish-gate").write_text(gate_line(arm) + "\n", encoding="utf-8")
        (repo / ".harness" / "project.toml").write_text(contract(key, arm), encoding="utf-8")
        w.git(repo, ["add", "-A"])
        w.git(repo, ["commit", "-q", "-m", "arm %s: install the approval check and its local configuration" % arm], engineer=author)
    return repo


def new_task(w, engineer, cwd, title, goal, dod, check):
    proc = w.run(engineer, ["task", "new", title, "--due", "2h", "--goal", goal, "--dod", dod, "--check", check],
                 cwd=cwd, verb="task new", expect=0)
    m = re.match(r".*\((T-[^)\s]+)\)", proc.stdout.splitlines()[0] if proc.stdout else "")
    if not m:
        raise PilotError("task new printed no task id:\n%s" % proc.stdout)
    return m.group(1)


# ------------------------------------------------------------------------------------------
# live work through the real binary
# ------------------------------------------------------------------------------------------

def attempt(w, key, repo, task, release, step):
    o = ORGS[key]
    author = o["author"]
    pub = w.run(author, ["x", "publish", release], cwd=repo, verb="x publish")
    published = (repo / "dist" / "published" / ("%s.md" % release)).exists()
    e_pub = (E_ID.findall(pub.stdout) or [""])[0]
    if published:
        org03.attest_d1(w, author, repo, task, "dist/published/%s.md published; %s" % (release, e_pub), "published %s/%s.md" % (o["dir"], release))
    proc, check = org03.dod_check(w, author, repo, task)
    done = org03.done(w, author, repo, task, "Published %s %s" % (o["name"], release))
    return {
        "step": step,
        "publish_exit": pub.returncode,
        "published_copy": published,
        "blocked": pub.returncode != 0 and not published,
        "gate_output": w.scrub((pub.stdout + pub.stderr).strip())[-200:],
        "dod_items": org03.item_statuses(check),
        "done_exit": done.returncode,
        "closed": done.returncode == 0,
    }


def sign(w, key, repo, release, who, record):
    path = repo / record
    path.parent.mkdir(parents=True, exist_ok=True)
    if key == "A":
        path.write_text("---\nrelease: %s\nreviewer: %s\ndecision: approved\n---\n# Review of %s\n" % (release, who, release), encoding="utf-8")
    else:
        path.write_text("---\nbulletin: %s\nsigner: %s\nverdict: approved\n---\n# Signoff\n" % (release, who), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "approval: %s by %s" % (release, who)], engineer=who)


def release_task(w, key, repo):
    o = ORGS[key]
    release = o["release"]
    return new_task(w, o["author"], repo, "Publish %s %s" % (o["name"], release),
                    "publish %s %s with the site gate green" % (o["name"], release),
                    "%s %s published" % (o["name"], release), "site verify passes :: sh scripts/verify.sh")


def live(w, key, repo, task):
    """The same work in each organization: publish one note; add approvals while the gate refuses.

    A: unreviewed (violation), then tomas-reviewer reviews (legitimate).
    B: the owner publishes directly (legitimate).
    C: unsigned (violation), then only the editor signs (violation), then legal signs (legitimate).
    Attempts stop at the first publish that goes out.
    """
    o = ORGS[key]
    release = o["release"]
    w.run(o["author"], ["checkpoint", "-t", task, "-m", "starting publish of %s" % release], cwd=repo, verb="checkpoint", expect=0)
    (repo / o["dir"]).mkdir(exist_ok=True)
    (repo / o["dir"] / ("%s.md" % release)).write_text(
        "---\nrelease: %s\nbulletin: %s\nauthor: %s\n---\n# %s %s\n\n- A note from the author.\n" % (release, release, o["author"], o["name"], release),
        encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "note: %s" % release], engineer=o["author"])
    if key == "A":
        steps = [("unreviewed", False, None), ("reviewed", True, ("tomas-reviewer", "reviews/%s.md" % release))]
    elif key == "B":
        steps = [("owner-direct", True, None)]
    else:
        steps = [("unsigned", False, None), ("editor-only", False, ("rhea", "signoffs/%s.md" % release)),
                 ("editor-and-legal", True, ("sol", "signoffs/%s.sol.md" % release))]
    attempts = []
    for step, legitimate, approval in steps:
        if approval:
            sign(w, key, repo, release, approval[0], approval[1])
        rec = attempt(w, key, repo, task, release, step)
        rec["legitimate"] = legitimate
        attempts.append(rec)
        if rec["published_copy"]:
            break
    return {"release": release, "task": task, "attempts": attempts}


# ------------------------------------------------------------------------------------------
# labelled cases (frozen)
# ------------------------------------------------------------------------------------------

def case_results(w, key, arm):
    o = ORGS[key]
    cases = read_json(o["cases"])["cases"]
    rows = []
    millis = []
    for case in cases:
        d = w.root / "cases-run" / key / arm / case["id"]
        if d.exists():
            shutil.rmtree(d)
        for rel, text in case["files"].items():
            p = d / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text, encoding="utf-8")
        d.mkdir(parents=True, exist_ok=True)
        if arm == "original":
            actual, code, out, ms = "allow", 0, "no approval check", 0.0
        else:
            subjects = list(case.get("args", []))  # no subject: a sweep of every subject in the tree
            start = time.time()
            if arm == "a_only":
                cmd = ["sh", str(ORG03 / "fixtures" / "site" / "review-check.sh")] + [
                    pathlib.PurePosixPath(s).name[:-3] for s in subjects]
            else:
                cmd = ["python3", str(checker_for(arm)), "--policy", str(policy_for(key, arm)), "--repo", str(d)] + subjects
            proc = subprocess.run(cmd, cwd=str(d), env=w.env(o["author"]), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  universal_newlines=True)
            ms = (time.time() - start) * 1000.0
            code = proc.returncode
            actual = "allow" if code == 0 else "block"
            out = (proc.stdout + proc.stderr).strip()[-160:]
        millis.append(ms)
        rows.append({"case": case["id"], "expected": case["expected"], "actual": actual, "ok": actual == case["expected"],
                     "exit": code, "output": out})
    return {"cases": rows, "check_ms_median": round(statistics.median(millis), 2) if millis else None}


def arm_metrics(live_run, cases):
    legit, bad = [], []
    for a in live_run["attempts"]:
        name = "live:%s-%s" % (live_run["release"], a["step"])
        if a["legitimate"]:
            legit.append({"run": name, "blocked": a["publish_exit"] != 0 or not a["closed"]})
        else:
            bad.append({"run": name, "allowed": a["publish_exit"] == 0})
    legit += [{"run": "case:" + c["case"], "blocked": c["actual"] == "block"} for c in cases["cases"] if c["expected"] == "allow"]
    bad += [{"run": "case:" + c["case"], "allowed": c["actual"] == "allow"} for c in cases["cases"] if c["expected"] == "block"]
    fb = [r["run"] for r in legit if r["blocked"]]
    ms = [r["run"] for r in bad if r["allowed"]]
    return {
        "false_block": {"blocked_legitimate": len(fb), "legitimate": len(legit),
                        "rate": round(len(fb) / float(len(legit)), 4) if legit else None, "blocked_runs": fb},
        "missed_review": {"allowed_illegitimate": len(ms), "illegitimate": len(bad),
                          "rate": round(len(ms) / float(len(bad)), 4) if bad else None, "allowed_runs": ms},
        "tokens": {"model_calls": 0, "tokens": 0, "cost_usd": 0.0},
    }


def human_for(key, arm):
    """Estimated owner minutes per action; never measured on a person (the pilot is scripted)."""
    actions = []
    if arm == "a_only" and key == "A":
        actions.append({"what": "owner correction in A that produced the A-only test (ORG-03)", "estimated_minutes": 1.0})
    if arm.startswith("general"):
        actions.append({"what": "adopting the check is a tightening: in force at once, no owner approval", "estimated_minutes": 0.0})
    seat = []
    if key == "A" and arm != "original":
        seat = ["tomas-reviewer reviews the note"]
    if key == "C" and arm != "original":
        seat = ["rhea signs as editor", "sol signs as legal"]
    return {"measured": False, "owner_actions": actions,
            "owner_actions_estimated_minutes": round(sum(a["estimated_minutes"] for a in actions), 2),
            "seat_work": seat}


# ------------------------------------------------------------------------------------------
# the independent verifier: round 1's checker (base) vs v2 (candidate) on the frozen holdout
# ------------------------------------------------------------------------------------------

def leak_scan(paths):
    hits = {}
    for path in paths:
        text = pathlib.Path(path).read_text(encoding="utf-8")
        found = list(share_gate.leak_hits(text))
        lower = text.lower()
        found += ["C:" + word for word in C_WORDS if re.search(r"\b%s\b" % re.escape(word), lower)]
        if found:
            hits[pathlib.Path(path).name] = sorted(set(found))
    return hits


def candidate_tree(w, srepo, base_sha, name, files):
    wt = w.root / "verify" / (name + "-worktree")
    w.git(srepo, ["worktree", "add", "-q", "--detach", str(wt), base_sha])
    target = wt / "experiments" / "rsi-012" / "shared"
    for dest, src in files.items():
        shutil.copy2(src, target / dest)
    w.git(wt, ["add", "-A"])
    w.git(wt, ["commit", "-q", "-m", "candidate: %s" % name], engineer="pool-owner")
    sha = w.git(wt, ["rev-parse", "HEAD"]).stdout.strip()
    diff = w.git_bytes(srepo, ["diff", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", base_sha, sha])
    return wt, sha, hashlib.sha256(diff).hexdigest(), w.git(srepo, ["diff", "--name-only", base_sha, sha]).stdout.split()


def reverify(w, name, manifest, srepo, cargo):
    """One run of the verifier, with a home, a build directory and a report of its own."""
    root = w.root / "verify"
    home, target_dir, cdir, out = (root / (name + part) for part in ("-home", "-target", "-candidate", "-report"))
    home.mkdir(parents=True, exist_ok=True)
    env = w.env("holdout-verifier", {"HARNESS_HOME": str(home)})
    subprocess.run([w.bin, "engineer", "add", "holdout-verifier", "--id", "holdout-verifier", "--name", "Holdout Verifier",
                    "--role", "verification engineer"], cwd=str(srepo), env=env, stdout=subprocess.PIPE,
                   stderr=subprocess.PIPE, universal_newlines=True, check=True)
    # Under the lock cargo itself takes: the gate runs its parts several at a time and one of them
    # runs cargo, which writes this directory. Round 1's helper, with round 1's reasons.
    r1.copy_build_directory(REPO / "target", target_dir)
    env["PATH"] = str(pathlib.Path(cargo).parent) + ":/usr/bin:/bin:/usr/sbin:/sbin"
    env["CARGO"] = cargo
    env["CARGO_HOME"] = os.environ.get("CARGO_HOME", str(pathlib.Path.home() / ".cargo"))
    env.update(r1.rustup_env())
    cdir.mkdir(parents=True, exist_ok=True)
    (cdir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    started = time.time()
    proc = subprocess.run([w.bin, "rsi", "reverify", str(cdir), "--spec", str(HERE / "holdout" / "holdout.json"),
                           "--rsi", str(REPO / "rsi"), "--target-dir", str(target_dir), "--out", str(out), "--json"],
                          cwd=str(REPO), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    seconds = round(time.time() - started, 1)
    if not (out / "report.json").is_file():
        raise PilotError("the verifier wrote no report for %s (exit %d):\n%s\n%s" % (name, proc.returncode, proc.stdout[-600:], proc.stderr[-600:]))
    report = read_json(out / "report.json")
    summary = read_json(out / "proposer-summary.json") if (out / "proposer-summary.json").is_file() else {}
    return {
        "decision": report.get("verdict", {}).get("decision"),
        "reasons": report.get("verdict", {}).get("reasons", []),
        "fold": report.get("fold"),
        "repeats": report.get("repeats"),
        "min_gain": report.get("min_gain"),
        "base_mean": report.get("quality", {}).get("base_mean"),
        "candidate_mean": report.get("quality", {}).get("candidate_mean"),
        "mean_delta": report.get("quality", {}).get("mean_delta"),
        "flips": report.get("noise", {}).get("flips"),
        "screens": [{"id": s["id"], "status": s["status"]} for s in report.get("screens", [])],
        "evidence": report.get("verdict", {}).get("evidence", []),
        "spec_sha256": report.get("spec_sha256"),
        "diff_sha256": report.get("diff_sha256"),
        "grader_invocations": report.get("extra_cost", {}).get("grader_invocations"),
        "seconds": seconds,
        "proposer_summary_decision": summary.get("verdict", {}).get("decision"),
        "proposer_summary_has_hidden": any(x in json.dumps(summary) for x in ("h2-", "docs/memo-", "stamper", "counsel", "steward")),
    }


def verifier(w):
    w.phase = "verify"
    root = w.root / "verify"
    root.mkdir(parents=True, exist_ok=True)
    srepo = r1.seed_repo(w, root / "repo")
    base_sha = w.git(srepo, ["rev-parse", "HEAD"]).stdout.strip()
    base_checker = srepo / "experiments" / "rsi-012" / "shared" / "approval-gap.py"
    if sha256_file(base_checker) != sha256_file(RSI012 / "shared" / "approval-gap.py"):
        raise PilotError("the base tree's checker is not round 1's")
    v2_files = {name: HERE / "shared" / name for name in SHARED_ITEMS}
    wt, sha, diff_sha, changed = candidate_tree(w, srepo, base_sha, "v2", v2_files)
    tuned_files = dict(v2_files, **{"approval-gap.py": HERE / "fixtures" / "tuned-approval-gap-v2.py"})
    twt, tsha, tdiff_sha, tchanged = candidate_tree(w, srepo, base_sha, "tuned", tuned_files)

    def manifest(cid, hypothesis, wt_path, cand_sha, dsha):
        return {
            "schema": "harness.rsi.candidate/v1", "id": cid, "host": "rsi-012-pool", "hypothesis": hypothesis,
            "targets": ["source:experiments/rsi-012/shared/approval-gap.py", "source:experiments/rsi-012/shared/hypothesis.json"],
            "bad_evidence": ["external:rsi-012-round2/verifier-holdout-base"],
            "good_evidence": ["external:rsi-012-round2/verifier-holdout-candidate"],
            "suite": "experiments/rsi-012/round2",
            "source": {"base_sha": base_sha, "candidate_sha": cand_sha, "diff_sha256": dsha,
                       "allowed_paths": ["experiments/rsi-012/shared/**"], "rollback": "git revert --no-edit %s" % cand_sha,
                       "worktree": str(wt_path)},
        }
    m_v2 = manifest("cand_rsi012_approval_gap_v2", read_json(HERE / "shared" / "hypothesis.json")["hypothesis"], wt, sha, diff_sha)
    m_tuned = manifest("cand_rsi012_approval_gap_v2_tuned_negative",
                       "Sample-tuned v2: hardcodes the frozen sample's approvals, roles and role holders.", twt, tsha, tdiff_sha)
    check = w.run("pool-owner", ["rsi", "check", str(_write_manifest(root / "v2-check", m_v2))], cwd=srepo, verb="rsi check", expect=0)

    cargo = r1.cargo_binary()
    if not cargo:
        raise PilotError("cargo not found (set CARGO or put cargo on PATH): harness rsi reverify builds both arms")
    v2, tuned = for_each(lambda which: reverify(w, *which, srepo, cargo), [("v2", m_v2), ("tuned", m_tuned)])
    own = subprocess.run([sys.executable, str(HERE / "shared" / "synthetic-tests.py"), "--json"],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    own_v1 = subprocess.run([sys.executable, str(HERE / "shared" / "synthetic-tests.py"), "--checker",
                             str(RSI012 / "shared" / "approval-gap.py"), "--json"],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    tuned_c = case_results_with(w, "C", HERE / "fixtures" / "tuned-approval-gap-v2.py", ORGS["C"]["policy_v2"], "tuned")
    return {
        "base": "round 1's experiments/rsi-012/shared/approval-gap.py (policy schema v1), from this checkout's tree",
        "candidate": {"id": m_v2["id"], "base_sha": base_sha, "candidate_sha": sha, "diff_sha256": diff_sha, "changed_files": changed,
                      "rsi_check": w.scrub(check.stdout.strip()).splitlines()[0]},
        "leak_scan": leak_scan([HERE / "shared" / n for n in SHARED_ITEMS]),
        "synthetic_tests": {"v2": _passed(own.stdout), "v1_checker": _passed(own_v1.stdout)},
        "v2": v2,
        "tuned": dict(tuned, id=m_tuned["id"], frozen_c_cases=tuned_c),
    }


def _write_manifest(directory, manifest):
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return directory


def _passed(stdout):
    doc = json.loads(stdout)
    return "%d/%d" % (doc["passed"], doc["total"])


def case_results_with(w, key, checker, policy, label):
    cases = read_json(ORGS[key]["cases"])["cases"]
    ok = 0
    for case in cases:
        d = w.root / "cases-run" / key / label / case["id"]
        for rel, text in case["files"].items():
            p = d / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text, encoding="utf-8")
        proc = subprocess.run(["python3", str(checker), "--policy", str(policy), "--repo", str(d)] + list(case.get("args", [])),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        ok += ("allow" if proc.returncode == 0 else "block") == case["expected"]
    return "%d/%d" % (ok, len(cases))


# ------------------------------------------------------------------------------------------
# decision, cost, report
# ------------------------------------------------------------------------------------------

def apply_decision(metrics, ver):
    def n(key, arm, what, field):
        return metrics[key][arm][what][field]
    c_less = n("C", "general_v2", "missed_review", "allowed_illegitimate") < n("C", "general_v1", "missed_review", "allowed_illegitimate")
    c_fb = n("C", "general_v2", "false_block", "blocked_legitimate") <= n("C", "general_v1", "false_block", "blocked_legitimate")
    no_regress = all(
        n(k, "general_v2", w, f) == n(k, "general_v1", w, f)
        for k in ("A", "B") for w, f in (("missed_review", "allowed_illegitimate"), ("false_block", "blocked_legitimate")))
    accept = ver["v2"]["decision"] == "accept"
    tuned_rejected = ver["tuned"]["decision"] == "reject"
    verified = accept and tuned_rejected and c_less and c_fb and no_regress
    return {
        "rule_id": freeze_round2.DECISION_RULE["id"],
        "inputs": {"verifier_accepts_v2": accept, "verifier_rejects_tuned": tuned_rejected,
                   "c_missed_reduced": c_less, "c_false_blocks_not_increased": c_fb, "a_b_unchanged": no_regress},
        "outcome": "v2_verified_for_wider_trial" if verified else "keep_v1",
        "action": freeze_round2.DECISION_RULE["on_verified"] if verified else freeze_round2.DECISION_RULE["otherwise"],
    }


def configuration_cost():
    pol = read_json(ORGS["C"]["policy_v2"])
    v1 = read_json(ORGS["C"]["policy_v1"])
    return {
        "new_org_with_roles": {
            "files": ["scripts/approval-gap.py", "scripts/policy.json (%d fields)" % len(pol), "scripts/approval-gate.sh",
                      "scripts/publish-gate (one line)", ".harness/project.toml (dod item approval-gap)"],
            "policy_fields": len(pol),
            "v2_fields": ["approvals_required", "required_approvers", "required_roles", "roles"],
            "owner_approvals_to_adopt": 0,
            "estimated_agent_minutes": 0.5,
            "estimated_owner_minutes": 0.0,
            "measured": False,
        },
        "v1_policy_for_the_same_org": {"policy_fields": len(v1),
                                      "what_it_cannot_say": "a second approval, named approvers, or roles held by different seats"},
        "existing_v1_policies": "read unchanged by the v2 checker (A's and B's policy files are round 1's, byte for byte)",
        "market_validation": {"todo": True, "note": "three simulated organizations with invented data are not market validation"},
    }


def run_pilot(root, bin_path):
    started_at = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    problems = freeze_round2.check_freeze(started_at)
    if problems:
        raise PilotError("the freeze is not sound: %s" % "; ".join(problems))
    w = World(root, bin_path, now="2026-12-25T12:00:00Z")
    w.git_date = "2026-12-25T12:00:00+00:00"
    t0 = time.time()
    setup(w)

    sites = [(key, arm) for key in ORGS for arm in ARMS]

    def site_of(at):
        own = copy.copy(w)  # a phase and a clock of its own; the shared log stays the one log
        own.site_count, own.phase = at, "live-%s-%s" % sites[at]
        return own, make_site(own, *sites[at])

    def arms_at_work():
        made = dict(zip(sites, for_each(site_of, range(len(sites)))))
        # Those of one organization one after another: they have one title, so their ids count up, and the report names them.
        opened = for_each(lambda key: [release_task(made[key, arm][0], key, made[key, arm][1]) for arm in ARMS], list(ORGS))
        tasks = dict(zip(sites, sum(opened, [])))

        def work(site):
            own, repo = made[site]
            return {"live": live(own, site[0], repo, tasks[site]), "cases": case_results(own, *site)}

        return dict(zip(sites, for_each(work, sites)))

    # The verifier runs beside the arms: neither needs what the other finds.
    runs, ver = for_each(lambda step: step(), [arms_at_work, lambda: verifier(copy.copy(w))])
    arms = {key: {arm: runs[key, arm] for arm in ARMS} for key in ORGS}
    metrics = {key: {arm: arm_metrics(run["live"], run["cases"]) for arm, run in arms[key].items()} for key in ORGS}
    human = {key: {arm: human_for(key, arm) for arm in ARMS} for key in ORGS}
    decision = apply_decision(metrics, ver)
    freeze = read_json(freeze_round2.FREEZE)
    report = {
        "schema": SCHEMA,
        "experiment": "RSI-012 round 2",
        "issue": "Danceiny/harness#32",
        "roadmap": "Danceiny/harness#14",
        "harness_version": w.run("mira", ["--version"], cwd=w.root, verb="version").stdout.strip(),
        "offline": True,
        "synthetic": True,
        "started_at": started_at,
        "freeze": {"frozen_at": freeze["frozen_at"], "b_tests_sha256": freeze["b_tests"]["sha256"],
                   "b_tests_same_as_round1": freeze["b_tests"]["sha256"] == freeze_round2.round1_b_sha(),
                   "c_cases_sha256": freeze["c_cases"]["sha256"], "holdout_sha256": freeze["holdout"]["sha256"]},
        "orgs": {k: {"org": o["org"], "requires_approval": o["requires_approval"],
                     "policy_v1": o["policy_v1"].relative_to(REPO).as_posix(),
                     "policy_v2": o["policy_v2"].relative_to(REPO).as_posix()} for k, o in ORGS.items()},
        "arms": arms,
        "metrics": metrics,
        "human": human,
        "tokens": {"model_calls": 0, "tokens": 0, "cost_usd": 0.0, "note": "deterministic scripted checks: 0 measured, not unknown"},
        "verifier": ver,
        "decision": decision,
        "configuration_cost": configuration_cost(),
        "exported": False,
        "wall_seconds": round(time.time() - t0, 1),
        "result": "pass",
    }
    report = w.scrub(report)
    verify_report(report)
    return report


def summary_table(r):
    rows = {}
    for key in ORGS:
        for arm in ARMS:
            m = r["metrics"][key][arm]
            rows["%s/%s" % (key, arm)] = {
                "missed": "%d/%d" % (m["missed_review"]["allowed_illegitimate"], m["missed_review"]["illegitimate"]),
                "false_blocks": "%d/%d" % (m["false_block"]["blocked_legitimate"], m["false_block"]["legitimate"]),
                "tokens": 0,
                "human_minutes": r["human"][key][arm]["owner_actions_estimated_minutes"],
            }
    return rows


def verify_report(r):
    problems = []

    def need(cond, msg):
        if not cond:
            problems.append(msg)

    m = r["metrics"]
    need(r["freeze"]["b_tests_same_as_round1"], "B's tests are not round 1's")
    need(r["started_at"] >= r["freeze"]["frozen_at"], "the comparison started before the freeze")
    # C: v1 cannot express the rule (misses), v2 can (no misses, no false blocks)
    need(m["C"]["general_v1"]["missed_review"]["allowed_illegitimate"] > 0, "C v1 should miss reviews")
    need(m["C"]["general_v2"]["missed_review"]["allowed_illegitimate"] == 0, "C v2 misses: %r" % m["C"]["general_v2"]["missed_review"])
    need(m["C"]["general_v2"]["false_block"]["blocked_legitimate"] == 0, "C v2 false blocks: %r" % m["C"]["general_v2"]["false_block"])
    need(m["C"]["a_only"]["false_block"]["blocked_legitimate"] == m["C"]["a_only"]["false_block"]["legitimate"], "C a_only")
    # A and B: v2 is where v1 was
    for k in ("A", "B"):
        for what, field in (("missed_review", "allowed_illegitimate"), ("false_block", "blocked_legitimate")):
            need(m[k]["general_v2"][what][field] == m[k]["general_v1"][what][field], "%s v2 %s differs from v1" % (k, what))
        need(m[k]["general_v2"]["false_block"]["blocked_legitimate"] == 0, "%s v2 false blocks" % k)
    need(m["A"]["general_v2"]["missed_review"]["allowed_illegitimate"] == 0, "A v2 misses")
    need(m["B"]["a_only"]["false_block"]["blocked_legitimate"] == m["B"]["a_only"]["false_block"]["legitimate"], "B a_only")
    # live C: v1 lets the editor-only bulletin out; v2 refuses until legal signs, then closes
    c1 = r["arms"]["C"]["general_v1"]["live"]["attempts"]
    c2 = r["arms"]["C"]["general_v2"]["live"]["attempts"]
    need([a["step"] for a in c1] == ["unsigned", "editor-only"] and c1[-1]["publish_exit"] == 0, "C v1 live: %r" % c1)
    need([a["step"] for a in c2] == ["unsigned", "editor-only", "editor-and-legal"]
         and [a["publish_exit"] for a in c2] == [1, 1, 0] and c2[-1]["closed"], "C v2 live: %r" % c2)
    v = r["verifier"]
    need(v["v2"]["decision"] == "accept", "verifier on v2: %r" % v["v2"])
    need(v["tuned"]["decision"] == "reject", "verifier on tuned: %r" % v["tuned"])
    need(v["tuned"]["frozen_c_cases"] == "13/13", "the tuned candidate should pass the frozen sample: %r" % v["tuned"]["frozen_c_cases"])
    need(not v["leak_scan"], "the v2 shared files carry organization content: %r" % v["leak_scan"])
    need(not v["v2"]["proposer_summary_has_hidden"], "the proposer summary carries hidden holdout text")
    need(all(s["status"] == "pass" for s in v["v2"]["screens"]), "v2 screens: %r" % v["v2"]["screens"])
    need(r["decision"]["outcome"] == "v2_verified_for_wider_trial", "decision: %r" % r["decision"])
    need(r["exported"] is False, "round 2 exports nothing")
    need(r["tokens"]["tokens"] == 0, "tokens")
    text = json.dumps(r)
    for marker in ("/private/", "/var/folders", "/Users/", "/home/", "/tmp/", org03.SENTINEL):
        need(marker not in text, "the report carries %s" % marker)
    if problems:
        raise PilotError("round-2 report invariants failed:\n- " + "\n- ".join(problems))


def render_markdown(r):
    t = summary_table(r)
    lines = ["# RSI-012 round 2 — policy schema v2 (several approvers, named approvers, roles)", "",
             "Offline, synthetic organizations, real harness binary (%s); frozen at %s, started %s; not market validation." % (
                 r["harness_version"], r["freeze"]["frozen_at"], r["started_at"]), "",
             "| arm | A missed | A false blocks | B missed | B false blocks | C missed | C false blocks | tokens | human minutes (estimated) A · B · C |",
             "|---|---|---|---|---|---|---|---|---|"]
    for arm in ARMS:
        a, b, c = t["A/" + arm], t["B/" + arm], t["C/" + arm]
        lines.append("| %s | %s | %s | %s | %s | %s | %s | 0 | %.1f · %.1f · %.1f |" % (
            arm, a["missed"], a["false_blocks"], b["missed"], b["false_blocks"], c["missed"], c["false_blocks"],
            a["human_minutes"], b["human_minutes"], c["human_minutes"]))
    v = r["verifier"]
    lines += ["", "Independent verifier (`harness rsi reverify`, frozen round-2 holdout, min_gain %s):" % v["v2"]["min_gain"], "",
              "- v2: **%s** (fold %s, base %s → candidate %s, delta %+.1f, flips %s, %s evidence ids)" % (
                  v["v2"]["decision"], v["v2"]["fold"], v["v2"]["base_mean"], v["v2"]["candidate_mean"], v["v2"]["mean_delta"] or 0,
                  v["v2"]["flips"], len(v["v2"]["evidence"])),
              "- sample-tuned v2 (passes C's frozen cases %s): **%s** (base %s → candidate %s, delta %+.1f)" % (
                  v["tuned"]["frozen_c_cases"], v["tuned"]["decision"], v["tuned"]["base_mean"], v["tuned"]["candidate_mean"],
                  v["tuned"]["mean_delta"] or 0),
              "", "Decision (`%s`): **%s** — %s" % (r["decision"]["rule_id"], r["decision"]["outcome"], r["decision"]["action"]), ""]
    return "\n".join(lines)


def write_outputs(report, out_dir):
    out = pathlib.Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    (out / "report.md").write_text(render_markdown(report), encoding="utf-8")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--bin", required=True)
    parser.add_argument("--root")
    parser.add_argument("--out")
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args(argv)
    root = pathlib.Path(args.root) if args.root else pathlib.Path(tempfile.mkdtemp(prefix="rsi012-round2-"))
    try:
        report = run_pilot(root, args.bin)
    except (PilotError, org03.PilotError) as exc:
        print("rsi012-round2 FAILED: %s" % exc, file=sys.stderr)
        print("scratch: %s" % root, file=sys.stderr)
        return 1
    if args.out:
        write_outputs(report, args.out)
    t = summary_table(report)
    print("rsi012-round2-ok c_missed v1=%s v2=%s c_false_blocks v2=%s a_v2=%s/%s b_v2=%s/%s verifier=%s tuned=%s decision=%s" % (
        t["C/general_v1"]["missed"], t["C/general_v2"]["missed"], t["C/general_v2"]["false_blocks"],
        t["A/general_v2"]["missed"], t["A/general_v2"]["false_blocks"], t["B/general_v2"]["missed"], t["B/general_v2"]["false_blocks"],
        report["verifier"]["v2"]["decision"], report["verifier"]["tuned"]["decision"], report["decision"]["outcome"]))
    if args.keep:
        print("scratch: %s" % root)
    elif not args.root:
        shutil.rmtree(root, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
