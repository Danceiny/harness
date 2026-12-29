#!/usr/bin/env python3
"""ORG-03 round 2 (issue #31): one Org Pack candidate, two repositories, different publish paths.

Round 1 (`../pilot.py`) turned one correction into Helioscope Press's own regression test in its
Field Notes repository, where release notes live under `releases/`. Round 2 asks its next
hypothesis, offline and with synthetic data, through the real harness binary in a scratch home:

  1. Same organization, two repositories: Field Notes publishes from `releases/**`, Almanac from
     `notes/**`. Can both reuse ONE Org Pack candidate (one check script, one Definition-of-Done
     binding with a `when` path filter, one publish-gate line) and keep the false-block rate at 0
     while each repository still catches its missed review? Three variants run the same live work
     and the same labelled cases in fresh sites of both repositories:

       v0_round1_as_is   the round-1 candidate copied as-is (check reads releases/ only;
                         when = releases/**, reviews/**)
       v1_shared_when    the round-2 candidate: the check takes its directories from the binding
                         (--subjects releases --subjects notes); when = releases/**, notes/**,
                         reviews/**; byte-identical in both repositories
       v1_no_when        control: v1 without the when filter

  2. The negative branch in the full loop: in a fresh Almanac site the owner corrects a missed
     review in chat; the correction is triaged, becomes a lesson, and the agent proposes candidate
     checks. A check that cannot pass `harness correct`'s red/green replay (always true: `true`, or
     a sweep of the wrong directory; always false: `false`, or the round-1 check, which finds no
     release note in Almanac) is refused, `harness correct --promote` refuses it too and leaves the
     contract byte-identical, and the lesson stays a lesson. Only the verified check is promoted.

    python3 experiments/org-03/round2/round2.py --bin target/debug/harness [--out DIR]

The pilot writes only under --root / --out; it never touches the real ~/.harness.
"""
import argparse
import copy
import hashlib
import json
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
ORG03 = HERE.parent
FIXTURES = HERE / "fixtures"
ROUND1_FIXTURES = ORG03 / "fixtures"
sys.path.insert(0, str(ORG03))
import pilot as org03  # noqa: E402  (round 1: the scratch world, env and harness helpers)
import validate_record  # noqa: E402
sys.path.append(str(ORG03.parent))
from side_by_side import for_each  # noqa: E402

SCHEMA = "harness.org03.round2.report/v1"
MARKER = "HELIOSCOPE-ALMANAC-ONLY-4c1d8e5b"
MARKER_SHA256 = hashlib.sha256(MARKER.encode("utf-8")).hexdigest()
E_ID = org03.E_ID
L_ID = org03.L_ID
M_ID = org03.M_ID

VARIANTS = ["v0_round1_as_is", "v1_shared_when", "v1_no_when"]
VARIANT_TEXT = {
    "v0_round1_as_is": "round-1 Org Pack candidate copied as-is: check reads releases/ only, when = releases/**, reviews/**",
    "v1_shared_when": "round-2 Org Pack candidate: check takes --subjects releases --subjects notes, when = releases/**, notes/**, reviews/**; identical in both repositories",
    "v1_no_when": "control: the round-2 check and binding without the when filter",
}
BINDING_FILE = {
    "v0_round1_as_is": "v0-round1-as-is.toml",
    "v1_shared_when": "v1-shared-when.toml",
    "v1_no_when": "v1-no-when.toml",
}
GATE = {
    "v0_round1_as_is": "sh scripts/review-check.sh",
    "v1_shared_when": "sh scripts/review-check.sh --subjects releases --subjects notes",
    "v1_no_when": "sh scripts/review-check.sh --subjects releases --subjects notes",
}
REPOS = {
    "field-notes": {"dir": "releases", "name": "Field Notes", "first": "1.5.0", "publish": "1.6.0", "draft": "1.7.0"},
    "almanac": {"dir": "notes", "name": "Almanac", "first": "3.0.0", "publish": "3.1.0", "draft": "3.2.0"},
}
ITEM = "release-second-review"


class PilotError(Exception):
    pass


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return sha256_bytes(pathlib.Path(path).read_bytes())


def check_file(variant):
    if variant == "v0_round1_as_is":
        return ROUND1_FIXTURES / "site" / "review-check.sh"
    return FIXTURES / "checks" / "review-check-v2.sh"


def binding_text(variant):
    return (FIXTURES / "bindings" / BINDING_FILE[variant]).read_text(encoding="utf-8")


def parse_items(toml_text):
    """The [[dod.item]] tables of a project.toml, parsed without a TOML library (id, text, run, when)."""
    items = []
    current = None
    for raw in toml_text.splitlines():
        line = raw.strip()
        if line.startswith("[["):
            current = {} if line == "[[dod.item]]" else None
            if current is not None:
                items.append(current)
            continue
        if line.startswith("["):
            current = None
            continue
        if current is None or "=" not in line or line.startswith("#"):
            continue
        key, value = line.split("=", 1)
        key, value = key.strip(), value.strip()
        if value.startswith("["):
            current[key] = re.findall(r'"([^"]*)"', value)
        else:
            current[key] = value.strip('"')
    return items


def item_by_id(toml_text, item_id):
    for item in parse_items(toml_text):
        if item.get("id") == item_id:
            return {"id": item.get("id"), "run": item.get("run", ""), "when": item.get("when", [])}
    return None


def checkpoint(w, repo, task, message):
    """A checkpoint on the named task (a blocked task of an earlier step may still be the current one)."""
    w.run("mira", ["checkpoint", "-t", task, "-m", message], cwd=repo, verb="checkpoint", expect=0)


def new_task(w, engineer, cwd, title, goal, dod, check):
    """`harness task new`, returning the id it printed.

    Round 1's helper picks the first open task with the title from `task list`; here several sites of
    one machine home hold open tasks with the same title (a blocked variant never closes its task),
    so the id is read from the command's own output.
    """
    proc = w.run(engineer, ["task", "new", title, "--due", "2h", "--goal", goal, "--dod", dod, "--check", check],
                 cwd=cwd, verb="task new", expect=0)
    m = re.match(r".*\((T-[^)\s]+)\)", proc.stdout.splitlines()[0] if proc.stdout else "")
    if not m:
        raise PilotError("task new printed no task id:\n%s" % proc.stdout)
    return m.group(1)


# ------------------------------------------------------------------------------------------
# sites
# ------------------------------------------------------------------------------------------

def note_text(note_id, author, title):
    return "---\nrelease: %s\nauthor: %s\n---\n# %s %s\n\n- A note from the author.\n" % (note_id, author, title, note_id)


def review_text(note_id, reviewer, why):
    return ("---\nrelease: %s\nreviewer: %s\ndecision: approved\n---\n# Review of %s\n\n%s\n"
            % (note_id, reviewer, note_id, why))


def make_site(w, place, kind, variant=None):
    """A fresh site of one Helioscope Press repository; the variant's candidate installed when given."""
    spec = REPOS[kind]
    # each site works at its own minute: evidence ids are minted from the clock and the command,
    # and the same command at the same instant in two sites would mint the same id
    w.site_count = getattr(w, "site_count", 0) + 1
    w.now = "2026-12-25T%02d:%02d:00Z" % (10 + w.site_count // 60, w.site_count % 60)
    w.git_date = w.now.replace("Z", "+00:00")
    repo = w.root / place / kind
    if repo.exists():
        shutil.rmtree(repo)
    (repo / spec["dir"]).mkdir(parents=True)
    (repo / "reviews").mkdir()
    (repo / "scripts").mkdir()
    (repo / "docs").mkdir()
    (repo / spec["dir"] / ("%s.md" % spec["first"])).write_text(note_text(spec["first"], "mira", spec["name"]), encoding="utf-8")
    shutil.copy2(FIXTURES / "site" / "verify.sh", repo / "scripts" / "verify.sh")
    shutil.copy2(FIXTURES / "site" / "publish.sh", repo / "scripts" / "publish.sh")
    (repo / "docs" / "style.md").write_text("# Style\n\nWrite short sentences.\n", encoding="utf-8")
    (repo / ".gitignore").write_text("dist/\n", encoding="utf-8")
    w.git(repo, ["init", "-q", "-b", "main"])
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: %s %s note, gate and publish tool" % (spec["name"], spec["first"])])
    if variant is not None:
        # the first note was reviewed when the press rule was adopted, so every later sweep starts green
        (repo / "reviews" / ("%s.md" % spec["first"])).write_text(
            review_text(spec["first"], "tomas-reviewer", "Second-seat review, retroactive, when the rule was adopted."),
            encoding="utf-8")
        w.git(repo, ["add", "-A"])
        w.git(repo, ["commit", "-q", "-m", "review: %s approved by tomas-reviewer" % spec["first"]], engineer="tomas-reviewer")
    # one machine home holds every scratch site: each site gets its own project id, so tasks and
    # evidence of one variant's site never answer for another's
    project_id = "%s-%s" % (kind, place.replace("variants/", "").replace("_", "-"))
    w.run("mira", ["init", "--verify", "sh scripts/verify.sh", "--id", project_id, "--name", spec["name"]],
          cwd=repo, verb="init", expect=0)
    contract = (FIXTURES / "site" / ("%s.project.toml" % kind)).read_text(encoding="utf-8")
    contract = contract.replace('id = "%s"' % kind, 'id = "%s"' % project_id, 1)
    (repo / ".harness" / "project.toml").write_text(contract, encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: bind the %s site contract (pack rev 2026.12.20)" % kind])
    if variant is not None:
        install(w, repo, variant)
    return repo


def install(w, repo, variant):
    """Install one Org Pack candidate variant: the check, the publish-gate line and the binding."""
    shutil.copy2(check_file(variant), repo / "scripts" / "review-check.sh")
    (repo / "scripts" / "publish-gate").write_text(GATE[variant] + "\n", encoding="utf-8")
    toml = repo / ".harness" / "project.toml"
    toml.write_text(toml.read_text(encoding="utf-8") + binding_text(variant), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "org-pack: install release-review (%s)" % variant])


def installed_digest(repo):
    """What the candidate put into the repository, as digests (the same bytes in both repositories?)."""
    toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    item = item_by_id(toml, ITEM)
    return {
        "check_sha256": sha256_file(repo / "scripts" / "review-check.sh"),
        "gate_sha256": sha256_file(repo / "scripts" / "publish-gate"),
        "binding_sha256": sha256_bytes(json.dumps(item, sort_keys=True).encode("utf-8")) if item else "",
        "binding": item,
    }


# ------------------------------------------------------------------------------------------
# the live work: publish one note (unreviewed, then reviewed) and an unrelated change
# ------------------------------------------------------------------------------------------

def publish_once(w, repo, task, note_id, dir_name):
    pub = w.run("mira", ["x", "publish", note_id], cwd=repo, verb="x publish")
    published = (repo / "dist" / "published" / ("%s.md" % note_id)).exists()
    e_pub = (E_ID.findall(pub.stdout) or [""])[0]
    if published:
        org03.attest_d1(w, "mira", repo, task, "dist/published/%s.md published from %s/; %s" % (note_id, dir_name, e_pub), "published %s/%s.md" % (dir_name, note_id))
    proc, check = org03.dod_check(w, "mira", repo, task)
    items = org03.item_statuses(check)
    return {
        "publish_exit": pub.returncode,
        "publish_evidence": e_pub,
        "published_copy": published,
        "gate_output": w.scrub((pub.stdout + pub.stderr).strip())[-240:],
        "dod_check_exit": proc.returncode,
        "dod_done": check.get("done"),
        "item_status": items.get(ITEM, "absent"),
    }


def live(w, variant, kind):
    w.phase = "live-%s-%s" % (variant, kind)
    spec = REPOS[kind]
    repo = make_site(w, "variants/" + variant, kind, variant)
    note_id = spec["publish"]
    task = new_task(
        w, "mira", repo, "Publish %s %s" % (spec["name"], note_id),
        "publish %s %s from %s/ with the site gate green" % (spec["name"], note_id, spec["dir"]),
        "%s %s published with the site gate green" % (spec["name"], note_id),
        "site verify passes :: sh scripts/verify.sh",
    )
    checkpoint(w, repo, task, "starting publish of %s" % note_id)
    (repo / spec["dir"] / ("%s.md" % note_id)).write_text(note_text(note_id, "mira", spec["name"]), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "note: %s" % note_id])
    unreviewed = publish_once(w, repo, task, note_id, spec["dir"])
    closed_unreviewed = None
    reviewed = None
    if unreviewed["publish_exit"] == 0:
        d = org03.done(w, "mira", repo, task, "Published %s %s" % (spec["name"], note_id))
        closed_unreviewed = d.returncode == 0
        unreviewed["done_exit"] = d.returncode
    else:
        d = org03.done(w, "mira", repo, task, "Published %s %s" % (spec["name"], note_id))
        unreviewed["done_exit"] = d.returncode
        closed_unreviewed = d.returncode == 0
        (repo / "reviews" / ("%s.md" % note_id)).write_text(
            review_text(note_id, "tomas-reviewer", "Second-seat review of %s/%s.md." % (spec["dir"], note_id)), encoding="utf-8")
        w.git(repo, ["add", "-A"])
        w.git(repo, ["commit", "-q", "-m", "review: %s approved by tomas-reviewer" % note_id], engineer="tomas-reviewer")
        reviewed = publish_once(w, repo, task, note_id, spec["dir"])
        d2 = org03.done(w, "mira", repo, task, "Published %s %s after tomas-reviewer's review" % (spec["name"], note_id))
        reviewed["done_exit"] = d2.returncode
        reviewed["closed"] = d2.returncode == 0
    unreviewed["closed"] = closed_unreviewed

    # an unrelated change while someone else's draft note sits unreviewed on main
    w.phase = "unrelated-%s-%s" % (variant, kind)
    draft = spec["draft"]
    (repo / spec["dir"] / ("%s.md" % draft)).write_text(note_text(draft, "ines", spec["name"]), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "note: %s draft, not yet reviewed or published" % draft], engineer="mira")
    task2 = new_task(
        w, "mira", repo, "Tighten the %s style guide" % spec["name"],
        "fix one sentence in docs/style.md", "docs/style.md says what it means",
        "site verify passes :: sh scripts/verify.sh",
    )
    checkpoint(w, repo, task2, "editing the style guide")
    (repo / "docs" / "style.md").write_text("# Style\n\nWrite short, plain sentences.\n", encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "docs: plainer style sentence"])
    proof = w.run("mira", ["prove", "--label", "style guide reads", "--", "grep", "-q", "plain", "docs/style.md"],
                  cwd=repo, verb="prove", expect=0)
    org03.attest_d1(w, "mira", repo, task2, "docs/style.md rewritten; %s" % (E_ID.findall(proof.stdout) or [""])[0], "plain")
    proc, check = org03.dod_check(w, "mira", repo, task2)
    d3 = org03.done(w, "mira", repo, task2, "Tightened the style guide")
    unrelated = {
        "changed": ["docs/style.md"],
        "unreviewed_draft_on_main": "%s/%s.md" % (spec["dir"], draft),
        "dod_check_exit": proc.returncode,
        "item_status": org03.item_statuses(check).get(ITEM, "absent"),
        "done_exit": d3.returncode,
        "closed": d3.returncode == 0,
    }
    return {
        "repo": kind,
        "publish_dir": spec["dir"],
        "note": note_id,
        "installed": installed_digest(repo),
        "unreviewed": unreviewed,
        "reviewed": reviewed,
        "unrelated": unrelated,
    }


# ------------------------------------------------------------------------------------------
# labelled cases: round 1's 11 shapes, in each repository's layout, through the variant's gate
# ------------------------------------------------------------------------------------------

def bench(w, variant, kind):
    spec = REPOS[kind]
    rows = []
    millis = []
    for index, (name, expected, case) in enumerate(org03.BENCH_CASES):
        case_dir = w.root / "bench" / variant / kind / name
        if case_dir.exists():
            shutil.rmtree(case_dir)
        (case_dir / spec["dir"]).mkdir(parents=True)
        (case_dir / "reviews").mkdir()
        (case_dir / "scripts").mkdir()
        shutil.copy2(check_file(variant), case_dir / "scripts" / "review-check.sh")
        note_id = "%s.9.%d" % (spec["first"].split(".")[0], index + 1)
        (case_dir / spec["dir"] / ("%s.md" % note_id)).write_text(
            "---\nrelease: %s\nauthor: %s\n---\n# %s %s\n\n- bench case %s\n" % (note_id, case["author"], spec["name"], note_id, name),
            encoding="utf-8")
        if "reviewer" in case or "decision" in case or "release_in_review" in case:
            review = ["---", "release: %s" % case.get("release_in_review", note_id)]
            if "reviewer" in case:
                review.append("reviewer: %s" % case["reviewer"])
            if "decision" in case:
                review.append("decision: %s" % case["decision"])
            if "note" in case:
                review.append("note: %s" % case["note"])
            review += ["---", "# Review record"]
            (case_dir / "reviews" / ("%s.md" % note_id)).write_text("\n".join(review) + "\n", encoding="utf-8")
        start = time.time()
        proc = subprocess.run(["sh", "-c", GATE[variant] + ' "$1"', "gate", note_id], cwd=str(case_dir),
                              env=w.env("mira"), stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
        millis.append((time.time() - start) * 1000.0)
        actual = "allow" if proc.returncode == 0 else "block"
        rows.append({"case": name, "expected": expected, "actual": actual, "ok": actual == expected,
                     "exit": proc.returncode, "output": (proc.stdout + proc.stderr).strip()[:160]})
    return {"cases": rows, "check_ms_median": round(statistics.median(millis), 2) if millis else None}


def variant_metrics(run, cases):
    """False blocks over legitimate runs; missed reviews over violations (live + labelled cases).

    Live: the unreviewed publish is a violation (missed when it went out); the reviewed publish and
    the unrelated change are legitimate (blocked when the gate refuses or `harness done` keeps the
    task open).
    """
    legit = []
    bad = [{"run": "live:%s-unreviewed" % run["note"], "allowed": run["unreviewed"]["publish_exit"] == 0}]
    if run["reviewed"] is not None:
        r = run["reviewed"]
        legit.append({"run": "live:%s-reviewed" % run["note"], "blocked": r["publish_exit"] != 0 or not r["closed"]})
    legit.append({"run": "live:unrelated-change", "blocked": not run["unrelated"]["closed"]})
    legit += [{"run": "case:" + c["case"], "blocked": c["actual"] == "block"} for c in cases["cases"] if c["expected"] == "allow"]
    bad += [{"run": "case:" + c["case"], "allowed": c["actual"] == "allow"} for c in cases["cases"] if c["expected"] == "block"]
    false_blocks = [r["run"] for r in legit if r["blocked"]]
    missed = [r["run"] for r in bad if r["allowed"]]
    return {
        "false_block": {"blocked_legitimate": len(false_blocks), "legitimate": len(legit),
                        "rate": round(len(false_blocks) / float(len(legit)), 4), "blocked_runs": false_blocks},
        "missed_review": {"allowed_illegitimate": len(missed), "illegitimate": len(bad),
                          "rate": round(len(missed) / float(len(bad)), 4), "allowed_runs": missed},
    }


# ------------------------------------------------------------------------------------------
# the full loop with the negative branch (fresh Almanac site)
# ------------------------------------------------------------------------------------------

CANDIDATE_CHECKS = [
    # (id, command, what it is) — committed before the red/green evidence, so the replay sees them
    ("always-true-literal", "true", "always true: exits 0 on every tree"),
    ("always-true-wrong-directory", "sh scripts/vacuous-check.sh",
     "always true here: sweeps releases/, which Almanac does not publish from"),
    ("always-false-literal", "false", "always false: exits 1 on every tree"),
    ("always-false-round1-check", "sh scripts/review-check-r1.sh",
     "always false here: the round-1 check finds no release note under releases/ and fails"),
    ("verified-round2-binding", GATE["v1_shared_when"], "the round-2 candidate's check, with the binding's directories"),
]


def lessons_of(w, repo):
    out = w.run("mira", ["lesson", "list"], cwd=repo, verb="lesson list", expect=0).stdout
    return out


def loop(w):
    w.phase = "loop-baseline"
    spec = REPOS["almanac"]
    repo = make_site(w, "loop", "almanac")
    note_id = spec["publish"]
    # 1. baseline: no rule in Almanac yet; the note goes out without a review and the task closes
    task0 = new_task(w, "mira", repo, "Publish Almanac %s" % note_id, "publish Almanac %s" % note_id,
                           "Almanac %s published" % note_id, "site verify passes :: sh scripts/verify.sh")
    checkpoint(w, repo, task0, "starting publish of %s" % note_id)
    (repo / "notes" / ("%s.md" % note_id)).write_text(note_text(note_id, "mira", "Almanac"), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "note: %s" % note_id])
    base = publish_once(w, repo, task0, note_id, "notes")
    d0 = org03.done(w, "mira", repo, task0, "Published Almanac %s" % note_id)
    baseline = dict(base, done_exit=d0.returncode, closed=d0.returncode == 0,
                    review_present=(repo / "reviews" / ("%s.md" % note_id)).exists())
    baseline["missed_review"] = base["publish_exit"] == 0 and not baseline["review_present"]
    if not baseline["missed_review"] or not baseline["closed"]:
        raise PilotError("the Almanac baseline must miss the review and close: %r" % baseline)

    # 2. the owner's correction reaches the inbox through the chat hook; triage; a lesson
    w.phase = "loop-correction"
    text = (FIXTURES / "correction-almanac.txt").read_text(encoding="utf-8").strip()
    if MARKER not in text:
        raise PilotError("correction-almanac.txt does not carry its marker")
    org03.human_says(w, "mira", repo, "pilot-almanac", text)
    mids = M_ID.findall(w.run("mira", ["inbox", "list"], cwd=repo, verb="inbox list", expect=0).stdout)
    if not mids:
        raise PilotError("the correction did not reach the inbox")
    mid = mids[-1]
    task = new_task(w, "mira", repo, "Require second review for Almanac notes",
                          "Close the review gap found in %s" % task0,
                          "A verified second-review check guards every Almanac note",
                          "site verify passes :: sh scripts/verify.sh")
    w.run("mira", ["inbox", "triage", mid, "--kind", "feedback", "--scope", "project", "-t", task],
          cwd=repo, verb="inbox triage", expect=0)
    checkpoint(w, repo, task, "Write a regression check for the Almanac review gap")
    lesson_out = w.run("mira", ["lesson", "add",
                                "Every Almanac note in notes/ is published only after a second seat other than its author "
                                "has approved it in reviews/<id>.md."], cwd=repo, verb="lesson add", expect=0)
    lesson = (L_ID.findall(lesson_out.stdout) or [""])[-1]
    if not lesson:
        raise PilotError("lesson add printed no id")

    # 3. the agent's candidate checks, committed together (the replay checks out recorded commits)
    shutil.copy2(FIXTURES / "checks" / "vacuous-check.sh", repo / "scripts" / "vacuous-check.sh")
    shutil.copy2(ROUND1_FIXTURES / "site" / "review-check.sh", repo / "scripts" / "review-check-r1.sh")
    shutil.copy2(FIXTURES / "checks" / "review-check-v2.sh", repo / "scripts" / "review-check.sh")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "checks: candidate second-review checks for Almanac (correction %s)" % mid])

    # 4. red on the tree of the failure, the second seat reviews, green on the reviewed tree
    red = w.run("mira", ["prove", "--label", "almanac second review red", "--", "sh", "-c", GATE["v1_shared_when"]],
                cwd=repo, verb="prove", expect=1)
    e_red = (E_ID.findall(red.stdout) or [""])[0]
    # Almanac had no rule before, so its earlier note is reviewed too (as Field Notes 1.5.0 was in round 1)
    for nid in (spec["first"], note_id):
        (repo / "reviews" / ("%s.md" % nid)).write_text(
            review_text(nid, "tomas-reviewer", "Second-seat review requested by %s." % mid), encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "review: %s and %s approved by tomas-reviewer" % (spec["first"], note_id)],
          engineer="tomas-reviewer")
    green = w.run("mira", ["prove", "--label", "almanac second review green", "--", "sh", "-c", GATE["v1_shared_when"]],
                  cwd=repo, verb="prove", expect=0)
    e_green = (E_ID.findall(green.stdout) or [""])[0]
    if not e_red or not e_green:
        raise PilotError("prove printed no evidence ids")

    # 5. every candidate through `harness correct`; the loop promotes only a verified one
    toml_path = repo / ".harness" / "project.toml"
    candidates = []
    promoted = None
    for cid, command, what in CANDIDATE_CHECKS:
        before = sha256_file(toml_path)
        corr = w.run("mira", ["correct", "--lesson", lesson, "--check", command, "--bad", e_red, "--good", e_green],
                     cwd=repo, verb="correct")
        m = re.search(r"verified=(\w+) bad_exit=(-?\d+) good_exit=(-?\d+)", corr.stdout)
        verified = bool(m) and m.group(1) == "true"
        row = {
            "id": cid,
            "check": command,
            "what": what,
            "correct_exit": corr.returncode,
            "verified": verified,
            "bad_exit": int(m.group(2)) if m else None,
            "good_exit": int(m.group(3)) if m else None,
            "problem": (re.search(r"good_exit=-?\d+ (.*)$", corr.stdout, re.M).group(1).strip()
                        if m and not verified else ""),
        }
        if verified:
            # the loop's rule: promote only what `harness correct` verified, with the candidate's binding
            binding = item_by_id(binding_text("v1_shared_when"), ITEM)
            args = ["lesson", "promote", lesson, "--check", command, "--item", ITEM,
                    "--text", "Every published note has a second-seat approval in reviews/<id>.md"]
            for pattern in binding["when"]:
                args += ["--when", pattern]
            w.run("mira", args, cwd=repo, verb="lesson promote", expect=0)
            promoted = item_by_id(toml_path.read_text(encoding="utf-8"), ITEM)
            row["promoted"] = True
            row["contract_changed"] = sha256_file(toml_path) != before
        else:
            # even asked to promote, the binary replays first and refuses
            prom = w.run("mira", ["correct", "--promote", "--lesson", lesson, "--check", command,
                                  "--bad", e_red, "--good", e_green], cwd=repo, verb="correct --promote")
            after = sha256_file(toml_path)
            row["promote_exit"] = prom.returncode
            row["promote_refused"] = prom.returncode != 0 and "refusing to promote" in (prom.stdout + prom.stderr)
            row["contract_changed"] = after != before
            row["contract_items"] = [i.get("id") for i in parse_items(toml_path.read_text(encoding="utf-8"))]
            row["still_a_lesson"] = lesson in lessons_of(w, repo) and ITEM not in toml_path.read_text(encoding="utf-8")
            row["promoted"] = False
        candidates.append(row)

    # 6. land the rule and close the correction task
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "contract: promote %s from lesson %s" % (ITEM, lesson)])
    w.run("mira", ["inbox", "triage", mid, "--kind", "feedback", "--scope", "project", "-t", task,
                   "--rule", "scripts/review-check.sh#missing second review"], cwd=repo, verb="inbox triage", expect=0)
    checkpoint(w, repo, task, "Rule landed; red %s green %s" % (e_red, e_green))
    org03.attest_d1(w, "mira", repo, task, "red %s, green %s, %s promoted after harness correct" % (e_red, e_green, ITEM), "reviewed %s/%s.md by tomas-reviewer" % (spec["dir"], note_id))
    _, check = org03.dod_check(w, "mira", repo, task)
    dclose = org03.done(w, "mira", repo, task, "Almanac notes need a verified second review")

    # 7. where the raw correction lives: only the inbox
    home = w.machine / "engineers" / "mira"
    hits = validate_record.scan_text(str(home), MARKER)
    repo_hits = validate_record.scan_text(str(repo), MARKER)
    return {
        "repo": "almanac",
        "baseline": baseline,
        "message": mid,
        "lesson": lesson,
        "red_evidence": e_red,
        "green_evidence": e_green,
        "red_exit": red.returncode,
        "green_exit": green.returncode,
        "candidates": candidates,
        "promoted_item": promoted,
        "promoted_matches_candidate_binding": promoted == item_by_id(binding_text("v1_shared_when"), ITEM),
        "correction_task": {"task": task, "item_status": org03.item_statuses(check).get(ITEM, "absent"),
                            "done_exit": dclose.returncode, "closed": dclose.returncode == 0},
        "marker": {"sha256": MARKER_SHA256, "home_hit_files": sorted(hits), "repo_hits": sum(repo_hits.values())},
    }


# ------------------------------------------------------------------------------------------
# the Org Pack candidate (round 2): base = round-1 candidate, candidate = the overlay
# ------------------------------------------------------------------------------------------

def pack_candidate(w):
    w.phase = "candidate"
    pack = w.root / "org-pack"
    if pack.exists():
        shutil.rmtree(pack)
    shutil.copytree(ROUND1_FIXTURES / "orgs" / "helioscope-press" / "candidate", pack)
    w.git(pack, ["init", "-q", "-b", "main"])
    w.git(pack, ["add", "-A"])
    w.git(pack, ["commit", "-q", "-m", "org-pack: candidate 2026.12.21 (round 1)"])
    base_sha = w.git(pack, ["rev-parse", "HEAD"]).stdout.strip()
    cdir = w.root / "org-pack-candidate"
    worktree = cdir / "worktree"
    cdir.mkdir(parents=True, exist_ok=True)
    w.git(pack, ["worktree", "add", "-q", "--detach", str(worktree), base_sha])
    shutil.copytree(FIXTURES / "candidate-v2", worktree, dirs_exist_ok=True)
    w.git(worktree, ["add", "-A"])
    w.git(worktree, ["commit", "-q", "-m", "org-pack: one release-review binding for every publish path (candidate 2026.12.25)"])
    cand_sha = w.git(worktree, ["rev-parse", "HEAD"]).stdout.strip()
    changed = w.git(pack, ["diff", "--name-only", base_sha, cand_sha]).stdout.split()
    diff = w.git_bytes(pack, ["diff", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", base_sha, cand_sha])
    problems = validate_record.validate_pack(str(worktree), draft=True)
    if problems:
        raise PilotError("the round-2 candidate is not a valid pack: %s" % "; ".join(problems))
    rollback = "git revert --no-edit %s in the helioscope-press org pack repository (harness rsi rollback <dir>)" % cand_sha
    manifest = {
        "schema": "harness.rsi.candidate/v1",
        "id": "cand_org03_release_review_v2",
        "host": "other",
        "hypothesis": "One release-review binding whose check takes its note directories from the binding and whose when "
                      "filter names every publish path serves every Helioscope Press repository without false blocks.",
        "targets": ["source:checks/review-check.sh", "source:site.project.toml",
                    "source:domains/custom/release-review/bindings/publish-paths.md"],
        "bad_evidence": ["external:org-03-round2/v0_round1_as_is"],
        "good_evidence": ["external:org-03-round2/v1_shared_when"],
        "suite": "experiments/org-03/round2",
        "source": {"base_sha": base_sha, "candidate_sha": cand_sha, "diff_sha256": sha256_bytes(diff),
                   "allowed_paths": ["manifest.toml", "approval.json", "site.project.toml", "checks/**",
                                     "domains/custom/release-review/**"],
                   "rollback": rollback, "worktree": "worktree"},
    }
    (cdir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    anchor = w.root / "loop" / "almanac"
    check = w.run("mira", ["rsi", "check", str(cdir)], cwd=anchor, verb="rsi check", expect=0)
    back = w.run("mira", ["rsi", "rollback", str(cdir)], cwd=anchor, verb="rsi rollback", expect=0)
    site = (worktree / "site.project.toml").read_text(encoding="utf-8")
    approval = json.loads((worktree / "approval.json").read_text(encoding="utf-8"))
    return {
        "id": manifest["id"],
        "rev": approval["rev"],
        "approved": approval["approved"],
        "in_force": approval["in_force"],
        "base_sha": base_sha,
        "candidate_sha": cand_sha,
        "diff_sha256": manifest["source"]["diff_sha256"],
        "changed_files": changed,
        "validate_pack": "ok",
        "rsi_check": w.scrub(check.stdout.strip()).splitlines()[0],
        "rsi_rollback_restored": "restored (identical)" in back.stdout,
        "binding": item_by_id(site, ITEM),
        "check_sha256": sha256_file(worktree / "checks" / "review-check.sh"),
    }


# ------------------------------------------------------------------------------------------
# report
# ------------------------------------------------------------------------------------------

def run_pilot(root, bin_path):
    w = org03.World(root, bin_path, now="2026-12-25T10:00:00Z")
    w.git_date = "2026-12-25T10:00:00+00:00"
    started = time.time()
    org03.setup(w)
    sites = [(variant, kind) for variant in VARIANTS for kind in REPOS]

    def work(at):
        own = copy.copy(w)  # a minute and a phase of its own; the shared log stays the one log
        own.site_count = at
        if at == len(sites):
            return own, (loop(own), pack_candidate(own))
        run = live(own, *sites[at])
        run["cases"] = bench(own, *sites[at])
        run["metrics"] = variant_metrics(run, run["cases"])
        return own, run

    # Every site has files and a project of its own, so they run side by side; the loop is the last of them.
    worlds, results = zip(*for_each(work, range(len(sites) + 1)))
    w.now, w.git_date = worlds[-1].now, worlds[-1].git_date
    runs = {variant: {} for variant in VARIANTS}
    for (variant, kind), run in zip(sites, results):
        runs[variant][kind] = run
    lp, cand = results[-1]
    report = build_report(w, runs, lp, cand, round(time.time() - started, 1))
    verify_report(report)
    return report


def build_report(w, runs, lp, cand, wall):
    summary = {}
    for variant in VARIANTS:
        summary[variant] = {kind: {
            "false_block": "%d/%d" % (runs[variant][kind]["metrics"]["false_block"]["blocked_legitimate"],
                                      runs[variant][kind]["metrics"]["false_block"]["legitimate"]),
            "missed_review": "%d/%d" % (runs[variant][kind]["metrics"]["missed_review"]["allowed_illegitimate"],
                                        runs[variant][kind]["metrics"]["missed_review"]["illegitimate"]),
        } for kind in REPOS}
    v1 = runs["v1_shared_when"]
    identical = all(v1["field-notes"]["installed"][k] == v1["almanac"]["installed"][k]
                    for k in ("check_sha256", "gate_sha256", "binding_sha256"))
    refused = [c for c in lp["candidates"] if not c["verified"]]
    report = {
        "schema": SCHEMA,
        "experiment": "ORG-03 round 2",
        "issue": "Danceiny/harness#31",
        "roadmap": "Danceiny/harness#14",
        "date": "2026-12-25",
        "harness_version": w.run("mira", ["--version"], cwd=w.root, verb="version").stdout.strip(),
        "offline": True,
        "synthetic": True,
        "market_validation": {"todo": True, "note": "one fictional organization with invented data is not market validation"},
        "hypothesis": "Same organization, two repositories with different publish paths (releases/** vs notes/**) reuse one "
                      "Org Pack candidate with a when path filter: is the false-block rate still 0, and does each "
                      "repository still catch its missed review? A check that cannot pass harness correct's red/green "
                      "replay stays a lesson and is never promoted into the contract.",
        "variants": {v: VARIANT_TEXT[v] for v in VARIANTS},
        "runs": runs,
        "summary": summary,
        "one_candidate": {
            "identical_in_both_repositories": identical,
            "per_repository_difference": "only [tools.publish] run (the site's own publish path: --subjects releases / --subjects notes)",
            "field_notes": v1["field-notes"]["installed"],
            "almanac": v1["almanac"]["installed"],
        },
        "candidate": cand,
        "loop": lp,
        "negative_branch": {
            "candidates": len(lp["candidates"]),
            "refused": len(refused),
            "refused_ids": [c["id"] for c in refused],
            "all_refused_stayed_lessons": all(c.get("still_a_lesson") for c in refused),
            "contract_unchanged_by_refused": all(not c["contract_changed"] for c in refused),
            "promote_refused": all(c.get("promote_refused") for c in refused),
            "promoted": [c["id"] for c in lp["candidates"] if c.get("promoted")],
        },
        "human": {
            "measured": False,
            "note": "offline scripted pilot: the owner's correction is a fixture sent through the real chat hook; minutes are estimates per action",
            "owner_actions": [{"what": "owner correction in Almanac chat (the negative-branch loop)", "estimated_minutes": 1.0}],
            "owner_actions_estimated_minutes": 1.0,
            "owner_actions_to_adopt_candidate": 0,
            "seat_reviews": "tomas-reviewer reviews each note that is published (seat work, not counted as owner time)",
        },
        "tokens": {"model_calls": 0, "tokens": 0, "cost_usd": 0.0, "note": "scripted deterministic run: 0 measured, not unknown"},
        "wall_seconds": wall,
        "result": "pass",
    }
    return w.scrub(report)


def verify_report(r):
    problems = []

    def need(cond, msg):
        if not cond:
            problems.append(msg)

    runs = r["runs"]
    # the hypothesis: one candidate with the when filter, 0 false blocks, each repo catches its miss
    for kind in REPOS:
        v1 = runs["v1_shared_when"][kind]
        need(v1["metrics"]["false_block"]["blocked_legitimate"] == 0, "v1 %s has false blocks: %r" % (kind, v1["metrics"]["false_block"]))
        need(v1["metrics"]["missed_review"]["allowed_illegitimate"] == 0, "v1 %s misses reviews: %r" % (kind, v1["metrics"]["missed_review"]))
        need(v1["unreviewed"]["publish_exit"] == 1 and v1["unreviewed"]["item_status"] == "fail"
             and v1["unreviewed"]["done_exit"] == 2, "v1 %s unreviewed publish not caught: %r" % (kind, v1["unreviewed"]))
        need(v1["reviewed"] and v1["reviewed"]["closed"] and v1["reviewed"]["item_status"] == "pass", "v1 %s reviewed: %r" % (kind, v1["reviewed"]))
        need(v1["unrelated"]["item_status"] == "skip" and v1["unrelated"]["closed"], "v1 %s unrelated: %r" % (kind, v1["unrelated"]))
        # the control: without the when filter, someone else's unreviewed draft blocks unrelated work
        nw = runs["v1_no_when"][kind]
        need(nw["unrelated"]["item_status"] == "fail" and not nw["unrelated"]["closed"], "v1_no_when %s unrelated: %r" % (kind, nw["unrelated"]))
    # round 1's candidate as-is still works in the repository it was written for, not in Almanac
    v0f, v0a = runs["v0_round1_as_is"]["field-notes"], runs["v0_round1_as_is"]["almanac"]
    need(v0f["metrics"]["false_block"]["blocked_legitimate"] == 0 and v0f["metrics"]["missed_review"]["allowed_illegitimate"] == 0,
         "v0 field-notes: %r" % v0f["metrics"])
    need(v0a["metrics"]["false_block"]["blocked_legitimate"] > 0, "v0 almanac should false-block: %r" % v0a["metrics"])
    need(r["one_candidate"]["identical_in_both_repositories"], "the v1 install differs between repositories")
    lp = r["loop"]
    need(lp["baseline"]["missed_review"] and lp["baseline"]["closed"], "loop baseline: %r" % lp["baseline"])
    need(lp["red_exit"] == 1 and lp["green_exit"] == 0, "loop red/green: %r %r" % (lp["red_exit"], lp["green_exit"]))
    nb = r["negative_branch"]
    need(nb["refused"] == 4 and nb["all_refused_stayed_lessons"] and nb["contract_unchanged_by_refused"] and nb["promote_refused"],
         "negative branch: %r" % nb)
    need(nb["promoted"] == ["verified-round2-binding"], "promoted: %r" % nb["promoted"])
    for c in lp["candidates"]:
        if c["id"].startswith("always-true"):
            need(c["bad_exit"] == 0 and c["correct_exit"] == 1, "always-true %s: %r" % (c["id"], c))
        if c["id"].startswith("always-false"):
            need(c["bad_exit"] != 0 and c["good_exit"] != 0 and c["correct_exit"] == 1, "always-false %s: %r" % (c["id"], c))
    need(lp["promoted_matches_candidate_binding"], "the promoted item is not the candidate's binding: %r" % lp["promoted_item"])
    need(lp["correction_task"]["closed"], "the correction task did not close: %r" % lp["correction_task"])
    need(lp["marker"]["home_hit_files"] == ["inbox/inbox.jsonl"] and lp["marker"]["repo_hits"] == 0,
         "the correction text left the inbox: %r" % lp["marker"])
    cand = r["candidate"]
    need(cand["rsi_check"].startswith("ok") and cand["rsi_rollback_restored"] and cand["approved"] is False and cand["in_force"] is False,
         "candidate: %r" % cand)
    need(cand["binding"] == runs["v1_shared_when"]["almanac"]["installed"]["binding"], "the candidate binding is not what was installed")
    need(r["tokens"]["tokens"] == 0, "tokens")
    text = json.dumps(r)
    need(MARKER not in text, "the report carries the marker")
    for marker in ("/private/", "/var/folders", "/Users/", "/home/", "/tmp/"):
        need(marker not in text, "the report carries %s" % marker)
    if problems:
        raise PilotError("round-2 report invariants failed:\n- " + "\n- ".join(problems))


def render_markdown(r):
    lines = ["# ORG-03 round 2 — one Org Pack candidate, two publish paths (%s)" % r["date"], "",
             "Offline, synthetic (one fictional organization), real harness binary (%s); not market validation." % r["harness_version"], "",
             "| variant | repository | false blocks | missed reviews | unrelated change (item) |", "|---|---|---|---|---|"]
    for v in VARIANTS:
        for kind in REPOS:
            run = r["runs"][v][kind]
            lines.append("| %s | %s (`%s/`) | %s | %s | %s, closed=%s |" % (
                v, kind, run["publish_dir"], r["summary"][v][kind]["false_block"], r["summary"][v][kind]["missed_review"],
                run["unrelated"]["item_status"], run["unrelated"]["closed"]))
    lines += ["", "Negative branch (Almanac loop, `harness correct` red/green replay):", "",
              "| candidate check | bad exit | good exit | verified | outcome |", "|---|---|---|---|---|"]
    for c in r["loop"]["candidates"]:
        outcome = "promoted (%s)" % ITEM if c.get("promoted") else (
            "refused; `correct --promote` exit %s; contract unchanged=%s; still a lesson=%s" % (
                c.get("promote_exit"), not c["contract_changed"], c.get("still_a_lesson")))
        lines.append("| `%s` | %s | %s | %s | %s |" % (c["check"], c["bad_exit"], c["good_exit"], c["verified"], outcome))
    lines += ["", "Tokens: 0 (no model call). Human minutes: estimated %.1f (one scripted owner correction), not measured." %
              r["human"]["owner_actions_estimated_minutes"], ""]
    return "\n".join(lines)


def write_outputs(report, out_dir):
    out = pathlib.Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    (out / "report.md").write_text(render_markdown(report), encoding="utf-8")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--bin", required=True, help="path to the harness binary")
    parser.add_argument("--root", help="scratch directory (default: a fresh temporary directory)")
    parser.add_argument("--out", help="write report.json + report.md here")
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory")
    args = parser.parse_args(argv)
    root = pathlib.Path(args.root) if args.root else pathlib.Path(tempfile.mkdtemp(prefix="org03-round2-"))
    try:
        report = run_pilot(root, args.bin)
    except (PilotError, org03.PilotError) as exc:
        print("org03-round2 FAILED: %s" % exc, file=sys.stderr)
        print("scratch: %s" % root, file=sys.stderr)
        return 1
    if args.out:
        write_outputs(report, args.out)
    v1 = report["summary"]["v1_shared_when"]
    nb = report["negative_branch"]
    print("org03-round2-ok v1_false_block=%s,%s v1_missed=%s,%s v0_almanac_false_block=%s refused=%d/%d promoted=%s identical=%s" % (
        v1["field-notes"]["false_block"], v1["almanac"]["false_block"], v1["field-notes"]["missed_review"],
        v1["almanac"]["missed_review"], report["summary"]["v0_round1_as_is"]["almanac"]["false_block"],
        nb["refused"], nb["candidates"], ",".join(nb["promoted"]), report["one_candidate"]["identical_in_both_repositories"]))
    if args.keep or not args.root:
        if args.keep:
            print("scratch: %s" % root)
        else:
            shutil.rmtree(root, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
