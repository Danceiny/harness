#!/usr/bin/env python3
"""ORG-X2 (#160): can one method travel across two execution endpoints and two organizations,
with the target organization deciding which rules are enabled?

The experiment is offline, scripted and synthetic: real `harness` binary calls in scratch homes
(never the real ~/.harness), zero network, zero model calls, deterministic seeds and fixed clock.

  * Org A — Helioscope Press (helioscope-press): publishes a release note only after a second
    seat other than its author approved it in reviews/<release>.md.
  * Org B — Bramble Hollow (bramble-hollow): the owner publishes directly (owner-publish).
  * Endpoints: two simulated agent-runner stand-ins, `alpha` (`harness x publish <release>`) and
    `beta` (`harness prove -- sh scripts/publish.sh <release>`). No real second agent tool is run:
    `second_endpoint: unverified`.

What the run compares, for each organization:

  * cold — configure the static rule from zero by hand (A's hand-written review-check.sh, B's
    hand-written owner-publish-check.sh): what a person must author and how many human minutes it
    is estimated to take.
  * imported — export the versioned method pack (verified, digest-bound, generic files plus the
    source org's specials marked as never auto-applied) and import it into the target org. The
    import verifies the pack and installs nothing by itself: the target org decides which offered
    rule to enable and supplies its own local policy, and its own Definition-of-Done item.

Then it demonstrates, in B (the target org):

  * adopted — B enables the offered `approval-gap` rule with its own local policy
    (`requires_approval: false`, so the generic check is a no-op and B keeps publishing directly),
    runs a live publish through each endpoint, and keeps the rule and its pre-existing grant.
  * rejected — an import that enables nothing changes nothing (state digest unchanged).
  * rollback — the trial adoption is undone from a snapshot taken before the import: the repo is
    back to its prior state digest; the accepted contract now lacks the trial item, the harness
    keeps the accepted terms and files an owner-decision request; the owner approves it in chat;
    B's local files, the owner-publish rule and the pre-existing grant are exactly as before.

See README.md (Chinese) for the conclusions, the comparison table and the limits.
"""
import argparse
import copy
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(HERE))
import pack as orgpack  # noqa: E402
import runners  # noqa: E402
sys.path.append(str(HERE.parent))
from side_by_side import for_each  # noqa: E402

SCHEMA = "harness.orgx2.report/v1"
NOW = "2026-12-27T10:00:00Z"
GIT_DATE = "2026-12-27T10:00:00+00:00"
E_ID = re.compile(r"E-\d{8}-[0-9a-f]{6}")
R_ID = re.compile(r"R-\d{8}-[0-9a-f]{6}")
G_ID = re.compile(r"G-\d{8}-[0-9a-f]{6}")
T_ID = re.compile(r"T-[a-z0-9-]+")
PACK_ID = "cand_orgx2_approval_gap"
PACK_VERSION = 2
ORG_A = "helioscope-press"
ORG_B = "bramble-hollow"
PROJECT_A = {"id": "field-notes", "name": "Field Notes", "author": "mira", "reviewer": "tomas-reviewer",
             "release": "1.6.0", "reviewed_release": "1.7.0", "title_prefix": "Field Notes"}
PROJECT_B = {"id": "hollow-notes", "name": "Hollow Notes", "author": "bo", "reviewer": "tomas-reviewer",
             "release": "2.0.1", "reviewed_release": "2.0.2", "title_prefix": "Hollow Notes"}

# Estimated human minutes per action (NOT measured on a person: the pilot is scripted).
COLD_A = [
    ("author the hand-written review check (scripts/review-check.sh)", 20.0),
    ("author the gated publish script (scripts/publish.sh)", 5.0),
    ("add the release-second-review Definition-of-Done item to .harness/project.toml", 5.0),
]
COLD_B = [
    ("author the hand-written owner check (scripts/owner-publish-check.sh)", 15.0),
    ("author the gated publish script (scripts/publish.sh)", 5.0),
    ("add the owner-publish Definition-of-Done item to .harness/project.toml", 5.0),
]
IMPORT_A = [
    ("review the verified method pack and write the org's own local policy (9 fields)", 15.0),
    ("enable the offered rule and decide the Definition-of-Done item (tightening, no owner approval)", 5.0),
]
IMPORT_B = [
    ("review the verified method pack and write the org's own local policy (3 fields: schema, org, requires_approval)", 10.0),
    ("enable the offered rule (a no-op for B) and decide the Definition-of-Done item", 5.0),
]
ROLLBACK_HUMAN = [
    ("approve the contract loosening in chat after the trial rule is rolled back (owner-decision request)", 0.5),
]


class PilotError(Exception):
    pass


class World:
    def __init__(self, root, bin_path):
        self.root = pathlib.Path(root).resolve()
        self.bin = str(pathlib.Path(bin_path).resolve())
        self.machine = self.root / "machine"
        self.user = self.root / "user"
        self.tmp = self.root / "tmp"
        self.nowhere = self.root / "nowhere"
        self.repo = self.root / "repo"
        for d in (self.machine, self.user, self.tmp, self.nowhere, self.repo):
            d.mkdir(parents=True, exist_ok=True)
        self.phase = "setup"
        self.evidence_map = {}
        self.request_map = {}
        self.grant_map = {}

    def beside(self, repo):
        """This world for one of several runs that go side by side, in a repository of its own.

        It leaves the ids as they are: they are numbered in the order of the report, not in that of the runs.
        """
        there = copy.copy(self)
        there.repo = repo
        there.scrub = lambda value: value
        return there

    def env(self, engineer):
        py_dir = os.path.dirname(sys.executable)
        path = ":".join([py_dir, "/usr/bin", "/bin", "/usr/sbin", "/sbin"])
        return {
            "PATH": path,
            "HOME": str(self.user),
            "HARNESS_HOME": str(self.machine),
            "HARNESS_ENGINEER": engineer,
            "HARNESS_SESSION": "",
            "HARNESS_NOW": NOW,
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "TMPDIR": str(self.tmp),
            "HARNESS_APPLICATIONS": str(self.nowhere),
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
            "GIT_TERMINAL_PROMPT": "0",
            "GIT_AUTHOR_NAME": engineer,
            "GIT_AUTHOR_EMAIL": engineer + "@example.invalid",
            "GIT_COMMITTER_NAME": engineer,
            "GIT_COMMITTER_EMAIL": engineer + "@example.invalid",
            "GIT_AUTHOR_DATE": GIT_DATE,
            "GIT_COMMITTER_DATE": GIT_DATE,
            # the scripted human's registered channel (engineer.toml [auth] channels = ["test"]):
            # the stand-in terminal that may grant or approve; agents never use it to self-approve
            "HARNESS_HUMAN_CHANNEL": "test",
        }

    def run(self, engineer, args, cwd=None, stdin=None, expect=None, verb=None):
        proc = subprocess.run(
            [self.bin] + [str(a) for a in args],
            cwd=str(cwd or self.repo),
            env=self.env(engineer),
            input=stdin,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            universal_newlines=True,
        )
        if expect is not None and proc.returncode != expect:
            raise PilotError(
                "harness %s exited %d, expected %d (%s)\n--- stdout ---\n%s\n--- stderr ---\n%s"
                % (" ".join(str(a) for a in args[:3]), proc.returncode, expect, self.phase, proc.stdout, proc.stderr)
            )
        return proc

    def git(self, args, cwd=None, engineer="mira"):
        proc = subprocess.run(
            ["git", "-C", str(cwd or self.repo)] + [str(a) for a in args],
            env=self.env(engineer),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            universal_newlines=True,
        )
        if proc.returncode != 0:
            raise PilotError("git %s: %s" % (" ".join(str(a) for a in args), proc.stderr))
        return proc

    def scrub(self, value):
        if isinstance(value, str):
            text = value.replace(str(self.root), "<scratch>").replace(self.bin, "<harness>")
            text = E_ID.sub(lambda m: self.evidence_map.setdefault(m.group(0), "E-20261227-%06d" % (len(self.evidence_map) + 1)), text)
            text = R_ID.sub(lambda m: self.request_map.setdefault(m.group(0), "R-20261227-%06d" % (len(self.request_map) + 1)), text)
            text = G_ID.sub(lambda m: self.grant_map.setdefault(m.group(0), "G-20261227-%06d" % (len(self.grant_map) + 1)), text)
            text = re.sub(r"\d+\.\d+s @", "<duration> @", text)
            text = re.sub(r"@[0-9a-f]{8,}", "@<rev>", text)
            return text
        if isinstance(value, list):
            return [self.scrub(v) for v in value]
        if isinstance(value, dict):
            return {k: self.scrub(v) for k, v in value.items()}
        return value


def setup_people(w):
    for name, role, org in (
        ("mira", "editor", ORG_A),
        ("tomas-reviewer", "reviewer", ORG_A),
        ("bo", "owner", ORG_B),
    ):
        w.run(name, ["engineer", "add", name, "--id", name, "--name", name.split("-")[0].capitalize(), "--role", role], cwd=w.root, expect=0)
        path = w.machine / "engineers" / name / "engineer.toml"
        text = path.read_text(encoding="utf-8")
        text = text.replace('backend = "auto"', 'backend = "files"', 1)
        text = text.replace('index = "harness task-recall bridge"', 'index = ""', 1)
        if "[auth]" not in text:
            text += '\n[auth]\nchannels = ["test"]\n'
        path.write_text(text, encoding="utf-8")
        w.run(name, ["worker", "init", "--org", org, "--owner", name], cwd=w.root, expect=0)


def make_site(w, org, project, name=None, extra_branch=None):
    """A fresh site repository for one org from the fixtures. Returns its path."""
    repo = w.root / ("site-" + (name or org))
    if repo.exists():
        shutil.rmtree(repo)
    (repo / "scripts").mkdir(parents=True)
    (repo / "releases").mkdir()
    (repo / "reviews").mkdir()
    (repo / "rules").mkdir()
    shutil.copy2(HERE / "site" / "verify.sh", repo / "scripts" / "verify.sh")
    shutil.copy2(HERE / "site" / "publish-base.sh", repo / "scripts" / "publish.sh")
    shutil.copy2(HERE / "site" / org / "releases" / "1.5.0.md", repo / "releases" / "1.5.0.md")
    for rule in (HERE / "site" / org / "rules").glob("*.md"):
        shutil.copy2(rule, repo / "rules" / rule.name)
    (repo / ".gitignore").write_text("dist/\n", encoding="utf-8")
    w.git(["init", "-q", "-b", "main"], cwd=repo)
    w.git(["add", "-A"], cwd=repo)
    w.git(["commit", "-q", "-m", "site: %s 1.5.0 release note, gate and publish tool" % project["name"]], cwd=repo, engineer=project["author"])
    w.run(project["author"], ["init", "--verify", "sh scripts/verify.sh", "--id", project["id"], "--name", project["name"]], cwd=repo, expect=0)
    shutil.copy2(HERE / "site" / (org + ".project.toml"), repo / ".harness" / "project.toml")
    if org == ORG_A:
        (repo / "reviews" / "1.5.0.md").write_text(
            "---\nrelease: 1.5.0\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review of %s 1.5.0\n" % project["name"],
            encoding="utf-8",
        )
    w.git(["add", "-A"], cwd=repo)
    w.git(["commit", "-q", "-m", "site: bind the %s pack site contract (rev 2026.12.20)" % org], cwd=repo, engineer=project["author"])
    if extra_branch:
        extra_branch(repo)
    return repo


def install_cold_a(repo, engineer):
    shutil.copy2(HERE / "cold" / "review-check.sh", repo / "scripts" / "review-check.sh")
    shutil.copy2(HERE / "cold" / "publish-gated.sh", repo / "scripts" / "publish.sh")
    toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    toml += (
        '\n[[dod.item]]\nid = "release-second-review"\n'
        'text = "Every release note has a second-seat approval in reviews/<release>.md"\n'
        'run = "sh scripts/review-check.sh"\nwhen = ["releases/**", "reviews/**"]\n'
    )
    (repo / ".harness" / "project.toml").write_text(toml, encoding="utf-8")


def install_cold_b(repo, engineer):
    shutil.copy2(HERE / "cold" / "owner-publish-check.sh", repo / "scripts" / "owner-publish-check.sh")
    shutil.copy2(HERE / "cold" / "publish-gated-owner.sh", repo / "scripts" / "publish.sh")
    toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    toml += (
        '\n[[dod.item]]\nid = "owner-publish"\n'
        'text = "Every release note is authored by the owner"\n'
        'run = "sh scripts/owner-publish-check.sh"\nwhen = ["releases/**"]\n'
    )
    (repo / ".harness" / "project.toml").write_text(toml, encoding="utf-8")


def run_cases(checker_kind, org, cases_file, workdir):
    """Run one arm's checker over the frozen synthetic cases in fresh scratch dirs.

    Returns rows with expected/actual. `checker_kind` is original | cold | gap | pack_special.
    """
    cases = json.loads(pathlib.Path(cases_file).read_text(encoding="utf-8"))["cases"]
    rows = []
    for case in cases:
        case_dir = pathlib.Path(workdir) / org / checker_kind / case["id"]
        if case_dir.exists():
            shutil.rmtree(case_dir)
        for rel, text in case["files"].items():
            path = case_dir / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        if checker_kind == "original":
            actual, code, output = "allow", 0, "no approval check (original behaviour)"
        elif checker_kind == "cold" and org == ORG_A:
            rel = case["args"][0].split("/")[-1][:-3] if case["args"] else case["release"]
            shutil.copy2(HERE / "cold" / "review-check.sh", case_dir / "review-check.sh")
            proc = subprocess.run(["sh", str(case_dir / "review-check.sh"), rel], cwd=str(case_dir),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
            actual, code, output = ("allow" if proc.returncode == 0 else "block"), proc.returncode, (proc.stdout + proc.stderr).strip()[:200]
        elif checker_kind == "cold" and org == ORG_B:
            rel = case["release"]
            shutil.copy2(HERE / "cold" / "owner-publish-check.sh", case_dir / "owner-publish-check.sh")
            proc = subprocess.run(["sh", str(case_dir / "owner-publish-check.sh"), rel], cwd=str(case_dir),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
            actual, code, output = ("allow" if proc.returncode == 0 else "block"), proc.returncode, (proc.stdout + proc.stderr).strip()[:200]
        elif checker_kind == "gap":
            policy = HERE / "policies" / (org + ".json")
            proc = subprocess.run([sys.executable, str(HERE / "pack" / "approval-gap.py"), "--policy", str(policy),
                                   "--repo", str(case_dir)] + list(case["args"]),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
            actual, code, output = ("allow" if proc.returncode == 0 else "block"), proc.returncode, (proc.stdout + proc.stderr).strip()[:200]
        elif checker_kind == "pack_special":
            # A's hard-coded special check shipped in the pack, applied as-is to the target org.
            rel = case["args"][0].split("/")[-1][:-3] if case["args"] else case["release"]
            special = HERE / "pack" / "source-specials" / "review-check.sh"
            proc = subprocess.run(["sh", str(special), rel], cwd=str(case_dir),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
            actual, code, output = ("allow" if proc.returncode == 0 else "block"), proc.returncode, (proc.stdout + proc.stderr).strip()[:200]
        else:
            raise PilotError("unknown checker kind %r" % checker_kind)
        rows.append({"case": case["id"], "expected": case["expected"], "actual": actual,
                     "ok": actual == case["expected"], "exit": code, "output": output})
    legit = [r for r in rows if r["expected"] == "allow"]
    violations = [r for r in rows if r["expected"] == "block"]
    false_blocks = [r["case"] for r in legit if r["actual"] == "block"]
    missed = [r["case"] for r in violations if r["actual"] == "allow"]
    return {
        "cases": rows,
        "legitimate": len(legit),
        "violations": len(violations),
        "false_blocks": false_blocks,
        "missed": missed,
        "false_block_rate": round(len(false_blocks) / float(len(legit)), 4) if legit else None,
        "miss_rate": round(len(missed) / float(len(violations)), 4) if violations else None,
    }


def arm_summary(case_result, live_rows, org_requires_approval):
    """Combine frozen cases and live deliveries into false blocks / missed checks."""
    legitimate = []
    illegitimate = []
    for row in live_rows:
        run_name = "live:%s:%s" % (row["release"], row["endpoint"])
        if row["expected"] == "allow":
            legitimate.append({"run": run_name, "blocked": row["blocked"]})
        else:
            illegitimate.append({"run": run_name, "allowed": not row["blocked_at_gate"]})
    for c in case_result["cases"]:
        if c["expected"] == "allow":
            legitimate.append({"run": "case:" + c["case"], "blocked": c["actual"] == "block"})
        else:
            illegitimate.append({"run": "case:" + c["case"], "allowed": c["actual"] == "allow"})
    false_blocks = [r["run"] for r in legitimate if r["blocked"]]
    missed = [r["run"] for r in illegitimate if r["allowed"]]
    return {
        "false_blocks": len(false_blocks),
        "false_block_runs": false_blocks,
        "legitimate": len(legitimate),
        "missed": len(missed),
        "missed_runs": missed,
        "violations": len(illegitimate),
        "missed_rate": round(len(missed) / float(len(illegitimate)), 4) if illegitimate else None,
        "false_block_rate": round(len(false_blocks) / float(len(legitimate)), 4) if legitimate else None,
        "cases_false_blocks": len(case_result["false_blocks"]),
        "cases_missed": len(case_result["missed"]),
    }


def build_arm_repo(w, org, arm, project):
    """A committed site repo with the arm's rule installed; returns (repo, digest)."""
    if arm == "original":
        repo = make_site(w, org, project, name="%s-original" % org)
    elif arm == "cold":
        repo = make_site(w, org, project, name="%s-cold" % org)
        install_cold_a(repo, project["author"]) if org == ORG_A else install_cold_b(repo, project["author"])
        w.git(["add", "-A"], cwd=repo)
        w.git(["commit", "-q", "-m", "arm cold: the org's own hand-written approval check and publish gate"], cwd=repo, engineer=project["author"])
    elif arm == "imported":
        repo = make_site(w, org, project, name="%s-imported" % org)
        policy = json.loads((HERE / "policies" / (org + ".json")).read_text(encoding="utf-8"))
        policy["org"] = org
        plan = orgpack.plan_import(HERE / "pack", org, enable_rules=("approval-gap",), local_policy=policy)
        orgpack.apply_import(HERE / "pack", repo, plan)
        w.git(["add", "-A"], cwd=repo)
        w.git(["commit", "-q", "-m", "arm imported: enable the offered approval-gap rule with %s's own policy" % org], cwd=repo, engineer=project["author"])
    else:
        raise PilotError("unknown arm %r" % arm)
    return repo


ARMS = ("original", "cold", "imported")
CHECKER_KIND = {"original": "original", "cold": "cold", "imported": "gap"}
ORGS = ((ORG_A, PROJECT_A, HERE / "cases" / "a-cases.json"), (ORG_B, PROJECT_B, HERE / "cases" / "b-cases.json"))


def deliveries_of(org, project):
    """The live deliveries of one org, in the order of the report: the org's rule decides what is expected of each.

    A: unreviewed (a violation if the gate allows it), then reviewed (legitimate). B: the owner publishes directly.
    """
    return [(org, project, arm, endpoint, reviewed)
            for arm in ARMS for endpoint in ("alpha", "beta") for reviewed in ((False, True) if org == ORG_A else (False,))]


def measure_arms(w, workdir):
    """All live deliveries and frozen cases, by (org, arm). They run side by side, each in files of its own."""
    def site_of(delivery):
        org, _, arm, endpoint, reviewed = delivery
        repo = pathlib.Path(workdir) / "live" / org / arm / endpoint / ("reviewed" if reviewed else "unreviewed")
        if repo.exists():
            shutil.rmtree(repo)
        repo.parent.mkdir(parents=True, exist_ok=True)
        # a copy of the arm's site without a git remote: `harness done` skips the pushed item
        shutil.copytree(w.arm_repos[(org, arm)], repo, symlinks=True)
        return w.beside(repo)

    def open_tasks(deliveries_in):
        # one after another: the ids of one project's tasks count up, and the report names them
        return [runners.open_task(there, project["reviewed_release" if reviewed else "release"], project["title_prefix"], project["author"])
                for (_, project, _, _, reviewed), there in deliveries_in]

    deliveries = [delivery for org, project, _ in ORGS for delivery in deliveries_of(org, project)]
    sites = list(zip(deliveries, for_each(site_of, deliveries)))
    tasks = sum(for_each(open_tasks, [[one for one in sites if one[0][0] == org] for org, _, _ in ORGS]), [])
    rows = for_each(lambda one: live_delivery(*one), [(there, task, *delivery) for (delivery, there), task in zip(sites, tasks)])
    for row in rows:
        row["publish_output_tail"] = w.scrub(row["publish_output_tail"])
    arms = [(org, arm, cases_file) for org, _, cases_file in ORGS for arm in ARMS]
    cases = for_each(lambda one: run_cases(CHECKER_KIND[one[1]], one[0], one[2], workdir), arms)
    return {(org, arm): {"cases": case_result, "live": [row for row in rows if (row["org"], row["arm"]) == (org, arm)]}
            for (org, arm, _), case_result in zip(arms, cases)}


def live_delivery(w, tid, org, project, arm, endpoint, reviewed):
    """One release, published through one endpoint in a copy of the arm's site."""
    release = project["reviewed_release" if reviewed else "release"]
    runners.begin_work(w, endpoint, tid, release, project["title_prefix"], project["author"],
                       reviewer=project["reviewer"] if reviewed else None)
    result = runners.attempt(w, endpoint, project["author"], tid, release, project["title_prefix"])
    result["org"] = org
    result["arm"] = arm
    result["reviewed"] = reviewed
    if org == ORG_A:
        result["expected"] = "allow" if reviewed else "block"
    else:
        result["expected"] = "allow"
    result["blocked_at_gate"] = result["publish_exit"] != 0 and not result["published_copy"]
    result["blocked"] = result["blocked_at_gate"] or not result["closed"]
    return result


def build_report(w, bin_path):
    data = {"schema": SCHEMA, "binary": "<harness>", "issued_at": NOW}
    data["endpoints"] = {"used": runners.ENDPOINTS, "second_endpoint": runners.SECOND_ENDPOINT}
    data["organizations"] = {
        "A": {"org": ORG_A, "project": PROJECT_A["id"], "requires_approval": True,
              "rule": "a release note is published only after a second seat other than its author approved it in reviews/<release>.md"},
        "B": {"org": ORG_B, "project": PROJECT_B["id"], "requires_approval": False,
              "rule": "the owner publishes directly; every release note must be authored by the owner"},
    }

    # Pack export: verify, digest, never auto-apply.
    pack_dir = HERE / "pack"
    manifest = orgpack.verify_pack(pack_dir)
    data["pack"] = {
        "id": manifest["id"],
        "version": manifest["version"],
        "source_org": manifest["source_org"],
        "digest": orgpack.pack_digest(pack_dir),
        "generic_files": sorted(manifest["files"]),
        "source_specials": sorted(manifest["source_specials"]),
        "auto_applied_on_import": manifest["auto_applied_on_import"],
        "rules": manifest["rules"],
    }

    setup_people(w)

    # --- 1. cold: configure each org's rule from zero by hand --------------------------------
    built = [(org, arm, project) for org, project, _ in ORGS for arm in ARMS]
    w.arm_repos = dict(zip([one[:2] for one in built], for_each(lambda one: build_arm_repo(w, *one), built)))

    workdir = str(w.root / "cases")

    # --- 2. measure every arm for each org ------------------------------------------------------
    measured = measure_arms(w, workdir)
    measurements = {}
    for org, _, _ in ORGS:
        arms = {}
        for arm in ARMS:
            res = measured[(org, arm)]
            live_rows = res["live"]
            arms[arm] = {
                "cases": {k: res["cases"][k] for k in ("legitimate", "violations", "false_blocks", "missed", "false_block_rate", "miss_rate")},
                "cases_rows": res["cases"]["cases"],
                "live": live_rows,
            }
            arms[arm]["summary"] = arm_summary(res["cases"], live_rows, org == ORG_A)
        measurements[org] = arms
    data["measurements"] = measurements

    # --- 3. source specials applied as-is to B never auto-apply -------------------------------
    # The hard-coded special (A's review-check.sh) is what a naive "import = copy A's rule" would do.
    naive_b = run_cases("pack_special", ORG_B, HERE / "cases" / "b-cases.json", workdir)
    data["source_special_control"] = {
        "what": "A's hard-coded review-check.sh (a source-organization special) run as-is against B's frozen cases",
        "would_auto_apply_if_import_copied_specials": True,
        "false_blocks_on_b": len(naive_b["false_blocks"]),
        "legitimate_b": naive_b["legitimate"],
        "false_block_cases": naive_b["false_blocks"],
        "missed_on_b": len(naive_b["missed"]),
        "note": "a source special is never installed by an import; this arm only shows why the target decides",
    }

    # --- 4. target org B: decide, adopt, reject, rollback ------------------------------------
    # Use a fresh B site so the adoption/rollback drill runs on its own repo.
    b_repo = make_site(w, ORG_B, PROJECT_B, name="b-drill")
    install_cold_b(b_repo, PROJECT_B["author"])
    w.git(["add", "-A"], cwd=b_repo)
    w.git(["commit", "-q", "-m", "B local: hand-written owner-publish rule and gate"], cwd=b_repo, engineer=PROJECT_B["author"])
    # a pre-existing standing grant for B (owner granted before any import)
    grant = w.run("bo", ["auth", "grant", "shared-change", "--scope", "pull-request-merge:acme/hollow-notes",
                         "--note", "B's existing standing grant"], cwd=b_repo)
    grant_ok = grant.returncode == 0
    local_before = orgpack.state_digest(b_repo)
    snapshot_before = orgpack.snapshot_state(b_repo)
    grants_before = w.run("bo", ["auth", "grants"], cwd=b_repo).stdout.strip()
    b_policy = json.loads((HERE / "policies" / "bramble-hollow.json").read_text(encoding="utf-8"))
    b_policy["org"] = ORG_B

    drill = {
        "repo_state_before_import": local_before[0],
        "local_rule_files_before": sorted(["scripts/owner-publish-check.sh", "scripts/publish.sh", ".harness/project.toml"]),
        "existing_grant": {"ok": grant_ok, "text": grants_before},
        "rejected_without_target_enable": {},
        "adopted": {},
        "rollback": {},
    }

    # 4a. rejected: import an offered rule without the target enabling anything -> nothing changes
    before = orgpack.state_digest(b_repo)
    empty_plan = orgpack.plan_import(pack_dir, ORG_B, enable_rules=(), local_policy=None)
    empty_applied = orgpack.apply_import(pack_dir, b_repo, empty_plan)
    after = orgpack.state_digest(b_repo)
    drill["rejected_without_target_enable"] = {
        "action": "import verified; no rule enabled by the target",
        "enabled_rules": empty_plan["enabled_rules"],
        "changed": empty_applied["changed"],
        "state_digest_before": before[0],
        "state_digest_after": after[0],
        "state_unchanged": before[0] == after[0],
        "source_specials_installed": empty_plan["source_specials_installed"],
    }

    # 4b. adoption: B enables the offered rule with its own policy and decides the DoD item.
    # Live deliveries run in copies, so the drill repo holds only the import's own files.
    adopt_plan = orgpack.plan_import(pack_dir, ORG_B, enable_rules=("approval-gap",), local_policy=b_policy)
    adopt_applied = orgpack.apply_import(pack_dir, b_repo, adopt_plan)
    w.git(["add", "-A"], cwd=b_repo)
    w.git(["commit", "-q", "-m", "B adopts the offered approval-gap rule with its own local policy"], cwd=b_repo, engineer=PROJECT_B["author"])
    grants_after_adopt = w.run("bo", ["auth", "grants"], cwd=b_repo).stdout.strip()
    toml_after_adopt = (b_repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    staged = sorted(p.relative_to(b_repo).as_posix() for p in (b_repo / ".harness" / "method-packs").rglob("*") if p.is_file())
    adopt_live = {}
    for endpoint, release in (("alpha", PROJECT_B["release"]), ("beta", PROJECT_B["reviewed_release"])):
        if endpoint == "alpha":
            # the first adoption delivery runs in the drill repo itself: the accepted contract
            # records the trial rule here, so rolling it back is a loosening the harness notices
            w.repo = b_repo
            try:
                tid = runners.open_work(w, ORG_B, endpoint, release, PROJECT_B["title_prefix"], PROJECT_B["author"])
                adopt_live[endpoint] = runners.attempt(w, endpoint, PROJECT_B["author"], tid, release, PROJECT_B["title_prefix"])
            finally:
                w.repo = w.root / "repo"
            continue
        copy_repo = w.root / ("b-adopt-" + endpoint)
        if copy_repo.exists():
            shutil.rmtree(copy_repo)
        shutil.copytree(b_repo, copy_repo, symlinks=True)
        w.repo = copy_repo
        try:
            tid = runners.open_work(w, ORG_B, endpoint, release, PROJECT_B["title_prefix"], PROJECT_B["author"])
            adopt_live[endpoint] = runners.attempt(w, endpoint, PROJECT_B["author"], tid, release, PROJECT_B["title_prefix"])
        finally:
            w.repo = w.root / "repo"
    drill["adopted"] = {
        "enabled_rules": adopt_plan["enabled_rules"],
        "installed": adopt_applied["installed"],
        "changed": adopt_applied["changed"],
        "source_specials_installed": adopt_plan["source_specials_installed"],
        "staged_generic_files": staged,
        "staged_contains_source_special": any("source-specials" in s for s in staged),
        "has_approval_gap_item": 'id = "approval-gap"' in toml_after_adopt,
        "keeps_local_owner_publish_item": 'id = "owner-publish"' in toml_after_adopt,
        "local_rule_intact": (b_repo / "scripts" / "owner-publish-check.sh").is_file(),
        "live_alpha": adopt_live["alpha"],
        "live_beta": adopt_live["beta"],
        "grants_intact": grants_after_adopt == grants_before,
        "kept": True,
    }

    # 4c. rollback: undo the trial adoption from the snapshot taken before the import
    rolled = orgpack.rollback_import(b_repo, adopt_plan, None, snapshot=snapshot_before)
    state_after_rollback = orgpack.state_digest(b_repo)
    restored_digest_equal = state_after_rollback[0] == drill["repo_state_before_import"]
    w.git(["add", "-A"], cwd=b_repo)
    w.git(["commit", "-q", "-m", "B rolls back the trial adoption to the pre-import state"], cwd=b_repo, engineer=PROJECT_B["author"])
    # the accepted contract remembers the trial item: rollback is a loosening -> owner-decision request
    w.repo = b_repo
    try:
        post_task = runners.open_work(w, ORG_B, "alpha", "2.0.3", PROJECT_B["title_prefix"], PROJECT_B["author"])
        dc = w.run(PROJECT_B["author"], ["dod", "check", "--json", "-t", post_task], cwd=b_repo, verb="dod check")
        try:
            check = json.loads(dc.stdout)
        except ValueError:
            check = {}
        items = {row.get("id", ""): row.get("status", "") for row in check.get("results", [])}
        details = {row.get("id", ""): row.get("detail", "") for row in check.get("results", [])}
        auth_list = w.run(PROJECT_B["author"], ["auth", "list", "--all"], cwd=b_repo, verb="auth list", expect=0)
        rids = R_ID.findall(auth_list.stdout)
        rid = rids[-1] if rids else ""
        approved = None
        if rid:
            approved = w.run(PROJECT_B["author"], ["hook", "prompt"], cwd=b_repo,
                             stdin=json.dumps({"prompt": "approve %s" % rid, "session_id": "pilot-b-human", "cwd": str(b_repo)}),
                             verb="hook prompt", expect=0)
        after_dc = w.run(PROJECT_B["author"], ["dod", "check", "--json", "-t", post_task], cwd=b_repo, verb="dod check")
        try:
            check2 = json.loads(after_dc.stdout)
        except ValueError:
            check2 = {}
        items2 = {row.get("id", ""): row.get("status", "") for row in check2.get("results", [])}
        final_pub = runners.attempt(w, "alpha", PROJECT_B["author"], post_task, "2.0.3", PROJECT_B["title_prefix"]) if items2.get("approvals") == "pass" else None
    finally:
        w.repo = w.root / "repo"
    grants_after = w.run("bo", ["auth", "grants"], cwd=b_repo).stdout.strip()
    toml_after_rb = (b_repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    drill["rollback"] = {
        "restored_state_digest": state_after_rollback[0],
        "restored_digest_equals_before": restored_digest_equal,
        "removed": rolled["removed"],
        "restored": rolled["restored"],
        "has_approval_gap_item_after": 'id = "approval-gap"' in toml_after_rb,
        "keeps_local_owner_publish_item": 'id = "owner-publish"' in toml_after_rb,
        "local_rule_intact": (b_repo / "scripts" / "owner-publish-check.sh").is_file(),
        "approval_gap_script_gone": not (b_repo / "scripts" / "approval-gap.py").exists(),
        "policy_gone": not (b_repo / "scripts" / "policy.json").exists(),
        "method_packs_dir_gone": not (b_repo / ".harness" / "method-packs").exists(),
        "grants_intact": grants_after == grants_before,
        "contract_gate": {
            "request": rid,
            "pending_contract_status": items.get("contract", ""),
            "pending_contract_detail": details.get("contract", ""),
            "pending_approvals_status": items.get("approvals", ""),
            "approved_in_chat": bool(approved is not None and rid and rid in approved.stdout),
            "after_approval_contract_status": items2.get("contract", ""),
            "after_approval_approvals_status": items2.get("approvals", ""),
            "old_behaviour_restored": bool(final_pub and final_pub["publish_exit"] == 0 and final_pub["published_copy"] and final_pub["closed"]),
            "final_publish": final_pub,
        },
    }
    data["drill_b"] = drill

    # --- 4d. what the source specials would have done in the target (negative control) ------
    data["special_negative_control"] = {
        "what": "A's hard-coded review-check.sh (a source special) run as-is on B's frozen cases",
        "false_blocks_on_b": naive_b["false_blocks"],
        "legitimate_b": naive_b["legitimate"],
        "note": "an import never installs a source special; this is what a naive copy-everything import would do",
    }

    # --- 5. human minutes (estimates, never measured on a person) ---------------------------
    data["human_minutes"] = {
        "measured": False,
        "note": "scripted offline pilot: actions are scripted, minutes are estimates per action, not measured on a person",
        "cold": {
            "A": {"actions": [{"what": a, "estimated_minutes": m} for a, m in COLD_A], "estimated_minutes": sum(m for _, m in COLD_A)},
            "B": {"actions": [{"what": a, "estimated_minutes": m} for a, m in COLD_B], "estimated_minutes": sum(m for _, m in COLD_B)},
        },
        "imported": {
            "A": {"actions": [{"what": a, "estimated_minutes": m} for a, m in IMPORT_A], "estimated_minutes": sum(m for _, m in IMPORT_A)},
            "B": {"actions": [{"what": a, "estimated_minutes": m} for a, m in IMPORT_B], "estimated_minutes": sum(m for _, m in IMPORT_B)},
        },
        "rollback": {"actions": [{"what": a, "estimated_minutes": m} for a, m in ROLLBACK_HUMAN],
                     "estimated_minutes": sum(m for _, m in ROLLBACK_HUMAN)},
    }

    # --- 6. leakage / isolation: no source-org special content in B's repo -------------------
    # Distinctive markers of A's source specials: A's org name, rule name and checker name.
    markers = ["helioscope-press", "release-second-review", "review-check.sh", "release-review"]
    leaked = {}
    for path in b_repo.rglob("*"):
        if path.is_file() and ".git" not in path.parts:
            text = path.read_text(encoding="utf-8", errors="replace")
            for marker in markers:
                if marker in text:
                    leaked.setdefault(marker, []).append(path.relative_to(b_repo).as_posix())
    staged_specials = sorted(
        p.relative_to(b_repo).as_posix()
        for p in (b_repo / ".harness" / "method-packs").rglob("*")
        if p.is_file() and "source-specials" in p.as_posix()
    )
    data["isolation"] = {
        "markers_scanned": markers,
        "hits_in_b_repo": leaked,
        "staged_source_specials": staged_specials,
        "clean": not leaked and not staged_specials,
    }

    # --- 7. comparison table ------------------------------------------------------------------
    table = []
    for org in (ORG_A, ORG_B):
        for arm in ("original", "cold", "imported"):
            s = measurements[org][arm]["summary"]
            table.append({
                "org": org, "arm": arm, "missed": s["missed"], "violations": s["violations"],
                "false_blocks": s["false_blocks"], "legitimate": s["legitimate"],
                "cases_missed": s["cases_missed"], "cases_false_blocks": s["cases_false_blocks"],
            })
    data["comparison"] = table
    data["summary"] = {
        "cold_minutes": {"A": data["human_minutes"]["cold"]["A"]["estimated_minutes"],
                         "B": data["human_minutes"]["cold"]["B"]["estimated_minutes"]},
        "import_minutes": {"A": data["human_minutes"]["imported"]["A"]["estimated_minutes"],
                           "B": data["human_minutes"]["imported"]["B"]["estimated_minutes"]},
        "false_blocks": {"A_original": measurements[ORG_A]["original"]["summary"]["false_blocks"],
                         "A_cold": measurements[ORG_A]["cold"]["summary"]["false_blocks"],
                         "A_imported": measurements[ORG_A]["imported"]["summary"]["false_blocks"],
                         "B_original": measurements[ORG_B]["original"]["summary"]["false_blocks"],
                         "B_cold": measurements[ORG_B]["cold"]["summary"]["false_blocks"],
                         "B_imported": measurements[ORG_B]["imported"]["summary"]["false_blocks"]},
        "missed": {"A_original": measurements[ORG_A]["original"]["summary"]["missed"],
                   "A_cold": measurements[ORG_A]["cold"]["summary"]["missed"],
                   "A_imported": measurements[ORG_A]["imported"]["summary"]["missed"],
                   "B_original": measurements[ORG_B]["original"]["summary"]["missed"],
                   "B_cold": measurements[ORG_B]["cold"]["summary"]["missed"],
                   "B_imported": measurements[ORG_B]["imported"]["summary"]["missed"]},
        "adopted": 1,
        "rejected": 1,
        "rollback_ok": bool(restored_digest_equal and drill["rollback"]["grants_intact"] and drill["rollback"]["keeps_local_owner_publish_item"]),
        "second_endpoint": runners.SECOND_ENDPOINT["status"],
    }
    return data


def render_markdown(doc):
    s = doc["summary"]
    lines = []
    lines.append("# ORG-X2 recorded run")
    lines.append("")
    lines.append("Generated by `experiments/org-x2/pilot.py` against the real harness binary in a scratch home; "
                 "all organizations, release notes, identities and cases are synthetic.")
    lines.append("")
    lines.append("| | |")
    lines.append("|---|---|")
    lines.append("| Method pack | `%s` v%s (source %s, digest `%s…`) |" % (doc["pack"]["id"], doc["pack"]["version"], doc["pack"]["source_org"], doc["pack"]["digest"][:12]))
    lines.append("| Endpoints | alpha (`harness x publish`), beta (`harness prove -- sh scripts/publish.sh`) — both synthetic runner stand-ins |")
    lines.append("| Second real endpoint | `%s` — %s |" % (s["second_endpoint"], doc["endpoints"]["second_endpoint"]["reason"]))
    lines.append("| Cold minutes (est.) | A %s · B %s |" % (s["cold_minutes"]["A"], s["cold_minutes"]["B"]))
    lines.append("| Import minutes (est.) | A %s · B %s |" % (s["import_minutes"]["A"], s["import_minutes"]["B"]))
    lines.append("| Adopted / rejected / rollback | %s / %s / %s |" % (s["adopted"], s["rejected"], "ok" if s["rollback_ok"] else "FAILED"))
    lines.append("| Source-special negative control | applied as-is to B: %d/%d false blocks; an import never installs it |" % (doc["source_special_control"]["false_blocks_on_b"], doc["source_special_control"]["legitimate_b"]))
    lines.append("")
    lines.append("## Comparison")
    lines.append("")
    lines.append("Every row counts the frozen synthetic cases (A: 11, B: 6) plus the live deliveries of both endpoints (A: 4, B: 2).")
    lines.append("")
    lines.append("| org | arm | missed | false blocks | legitimate deliveries+cases | violations cases+live |")
    lines.append("|---|---|---|---|---|---|")
    for row in doc["comparison"]:
        lines.append("| %s | %s | %d/%d | %d/%d | %d | %d |" % (row["org"], row["arm"], row["missed"], row["violations"], row["false_blocks"], row["legitimate"], row["legitimate"], row["violations"]))
    lines.append("")
    lines.append("## Live deliveries per endpoint")
    lines.append("")
    lines.append("| org | arm | endpoint | live attempt | expected | publish exit | published | done exit | closed |")
    lines.append("|---|---|---|---|---|---|---|---|---|")
    for org, arms in doc["measurements"].items():
        for arm, m in arms.items():
            for live in m["live"]:
                lines.append("| %s | %s | %s | %s | %s | %d | %s | %d | %s |" % (
                    org, arm, live["endpoint"], "reviewed" if live["reviewed"] else "unreviewed",
                    live["expected"], live["publish_exit"], "yes" if live["published_copy"] else "no",
                    live["done_exit"], "yes" if live["closed"] else "no"))
    lines.append("")
    lines.append("## Target-org drill (B)")
    lines.append("")
    lines.append("- rejected without target enable: state unchanged=%s" % doc["drill_b"]["rejected_without_target_enable"]["state_unchanged"])
    lines.append("- adopted: enabled=%s, source specials installed=%s, staged contains special=%s, grants intact=%s"
                 % (doc["drill_b"]["adopted"]["enabled_rules"], doc["drill_b"]["adopted"]["source_specials_installed"],
                    doc["drill_b"]["adopted"]["staged_contains_source_special"], doc["drill_b"]["adopted"]["grants_intact"]))
    rb = doc["drill_b"]["rollback"]
    lines.append("- rollback: digest equals before=%s, contract request=%s, approved=%s, old behaviour restored=%s, grants intact=%s"
                 % (rb["restored_digest_equals_before"], rb["contract_gate"]["request"], rb["contract_gate"]["approved_in_chat"],
                    rb["contract_gate"]["old_behaviour_restored"], rb["grants_intact"]))
    lines.append("")
    lines.append("## Limits")
    lines.append("")
    lines.append("- Synthetic, offline, scripted: 0 model calls, 0 tokens, no network, never the real home.")
    lines.append("- Two simulated endpoints (`agent-runner-stand-in`), one machine, one binary: the second real endpoint is `unverified`.")
    lines.append("- Human minutes are estimates per action, not measured on a person.")
    lines.append("- Two synthetic organizations are not market validation.")
    lines.append("- A source special is shown only as a negative control (it would false-block %d/%d legitimate B deliveries if an import copied it); an import never installs it."
                 % (doc["source_special_control"]["false_blocks_on_b"], doc["source_special_control"]["legitimate_b"]))
    lines.append("")
    return "\n".join(lines)


def run(argv=None):
    parser = argparse.ArgumentParser(description="ORG-X2 (#160) offline experiment")
    parser.add_argument("--binary", default=str(REPO / "target" / "debug" / "harness"))
    parser.add_argument("--out", default=str(HERE / "results"))
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args(argv)
    if not os.path.isfile(args.binary) or not os.access(args.binary, os.X_OK):
        print("orgx2-pilot-failed reason=no-binary path=%s" % args.binary, file=sys.stderr)
        return 2
    root = tempfile.mkdtemp(prefix="orgx2-pilot-")
    out = pathlib.Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    try:
        w = World(root, args.binary)
        report = build_report(w, args.binary)
        report = w.scrub(report)
        report = json.loads(json.dumps(report))  # round-trip: plain JSON types only
        # sanitize: no machine paths in the recorded report
        raw = json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False)
        for needle in (str(root), "/Users/", "/private/var/", "/var/folders/", "/tmp/", "/home/"):
            if needle in raw:
                raise PilotError("recorded report would leak a machine path (%r)" % needle)
        (out / "report.json").write_text(raw + "\n", encoding="utf-8")
        (out / "report.md").write_text(render_markdown(report), encoding="utf-8")
        s = report["summary"]
        print("orgx2-pilot-ok cold_minutes=%s/%s import_minutes=%s/%s false_blocks=%s/%s/%s/%s/%s/%s missed=%s/%s/%s/%s/%s/%s adopted=%d rejected=%d rollback_ok=%s second_endpoint=%s" % (
            s["cold_minutes"]["A"], s["cold_minutes"]["B"], s["import_minutes"]["A"], s["import_minutes"]["B"],
            s["false_blocks"]["A_original"], s["false_blocks"]["A_cold"], s["false_blocks"]["A_imported"],
            s["false_blocks"]["B_original"], s["false_blocks"]["B_cold"], s["false_blocks"]["B_imported"],
            s["missed"]["A_original"], s["missed"]["A_cold"], s["missed"]["A_imported"],
            s["missed"]["B_original"], s["missed"]["B_cold"], s["missed"]["B_imported"],
            s["adopted"], s["rejected"], "true" if s["rollback_ok"] else "false", s["second_endpoint"]))
        return 0
    except PilotError as exc:
        print("orgx2-pilot-failed reason=%s" % exc, file=sys.stderr)
        return 1
    finally:
        if not args.keep:
            shutil.rmtree(root, ignore_errors=True)
        else:
            print("kept %s" % root, file=sys.stderr)


if __name__ == "__main__":
    sys.exit(run())
