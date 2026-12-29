#!/usr/bin/env python3
"""ORG-03 pilot (issue #31): turn one work correction into the enterprise's own regression test.

Two fictional companies with opposite approval rules run the same work (publish a release note
through the site's publish tool) with the real harness binary in a scratch machine home:

  A  Helioscope Press (org helioscope-press)  a release note is published only after a second seat
                                              other than its author has approved it (reviews/<release>.md)
  B  Bramble Hollow   (org bramble-hollow)    the owner publishes directly; no second review

A's first run publishes Field Notes 1.5.0 without a second review and the task closes: A misses the
review. The owner then corrects the work in chat; the agent triages the correction as a project
requirement, writes a regression test, proves it red on the tree of the failure and green on the tree
where the mistake is absent (`harness correct`), promotes it into the project contract
(`harness lesson promote`) and into the publish gate, and generates a local Org Pack candidate
(a `harness.rsi.candidate/v1` source candidate validated by `harness rsi check`, with a PR draft and
a rollback demonstration by `harness rsi rollback`).

Rerun: A's same work without a review is refused by the publish gate and fails the Definition of
Done; with the reviewer's approval it publishes and closes. B runs the same work before and after
A's correction and asks for no approval either time. Revoking A's rule loosens the accepted
contract, which the owner approves in chat (`approve R-…`); publishing without a review succeeds
again.

Isolation: the raw correction text carries a unique marker. The scan checks it stays in A's private
inbox (memory holds only a path after the check lands) and is absent from B's engineer home and repo, the shared logs, the shared
export bundles (EKB snapshots of both companies, the Org Pack candidate export and its PR draft).
Cross-org reads from B are refused by the product (`cross-organization access refused`).

    python3 experiments/org-03/pilot.py --bin target/debug/harness [--out DIR] [--json PATH] [--md PATH]
"""
import argparse
import hashlib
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
FIXTURES = HERE / "fixtures"
SENTINEL = "HELIOSCOPE-A-ONLY-7f3a9c2e"
SENTINEL_SHA256 = hashlib.sha256(SENTINEL.encode("utf-8")).hexdigest()
SENTINEL_PREFIX = "HELIOSCOPE-A-ONLY"
E_ID = re.compile(r"E-\d{8}-[0-9a-f]{6}")
R_ID = re.compile(r"R-\d{8}-[0-9a-f]{6}")
L_ID = re.compile(r"L-\d+")
M_ID = re.compile(r"M-\d+")

sys.path.insert(0, str(HERE))
import validate_record  # noqa: E402  (local module next to this script)


class PilotError(Exception):
    pass


def scrubbed_bin(bin_path):
    return hashlib.sha256(pathlib.Path(bin_path).read_bytes()).hexdigest()


class World:
    def __init__(self, root, bin_path, now="2026-12-21T10:00:00Z"):
        self.root = pathlib.Path(root).resolve()
        self.bin = str(pathlib.Path(bin_path).resolve())
        self.now = now
        self.git_date = "2026-12-21T10:00:00+00:00"
        self.phase = "setup"
        self.entries = []
        self.machine = self.root / "machine"
        self.shared = self.root / "shared"
        self.tools = self.root / "tools"
        self.a = self.root / "a"
        self.b = self.root / "b"

    # -- environment ------------------------------------------------------------------------
    def env(self, engineer, extra=None):
        env = {
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "HOME": str(self.root / "user"),
            "HARNESS_HOME": str(self.machine),
            "HARNESS_ENGINEER": engineer,
            "HARNESS_SESSION": "",
            "HARNESS_NOW": self.now,
            "LANG": "en_US.UTF-8",
            "TZ": "UTC",
            "TMPDIR": str(self.root / "tmp"),
            "HARNESS_APPLICATIONS": str(self.root / "nowhere"),
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
            "GIT_TERMINAL_PROMPT": "0",
            "GIT_AUTHOR_NAME": engineer,
            "GIT_AUTHOR_EMAIL": engineer + "@example.invalid",
            "GIT_COMMITTER_NAME": engineer,
            "GIT_COMMITTER_EMAIL": engineer + "@example.invalid",
            "GIT_AUTHOR_DATE": self.git_date,
            "GIT_COMMITTER_DATE": self.git_date,
        }
        if extra:
            env.update(extra)
        return env

    def org_of(self, engineer):
        return "bramble-hollow" if engineer == "bo" else "helioscope-press"

    # -- shared log (no private text: verb, exit code, evidence ids, seconds only) -----------
    def log_line(self, entry):
        path = self.shared / "logs" / "pilot.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a", encoding="utf-8") as fh:
            fh.write(json.dumps(entry, sort_keys=True) + "\n")

    # -- process helpers --------------------------------------------------------------------
    def run(self, engineer, args, cwd, stdin=None, expect=None, verb=None):
        args = [str(a) for a in args]
        start = time.time()
        proc = subprocess.run(
            [self.bin] + args,
            cwd=str(cwd),
            env=self.env(engineer),
            input=stdin,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            universal_newlines=True,
        )
        seconds = time.time() - start
        if verb is None:
            words = []
            for token in args[:2]:
                if token.startswith("-") or "/" in token or token.startswith(".") or " " in token:
                    break
                words.append(token)
            verb = " ".join(words) or args[0]
        entry = {
            "at": self.now,
            "phase": self.phase,
            "org": self.org_of(engineer),
            "engineer": engineer,
            "verb": verb,
            "exit": proc.returncode,
            "evidence": E_ID.findall(proc.stdout or ""),
            "seconds": round(seconds, 3),
        }
        self.entries.append(entry)
        self.log_line(entry)
        if expect is not None and proc.returncode != expect:
            raise PilotError(
                "harness %s as %s (phase %s) exited %d, expected %d\n--- stdout ---\n%s\n--- stderr ---\n%s"
                % (verb, engineer, self.phase, proc.returncode, expect, proc.stdout, proc.stderr)
            )
        return proc

    def git(self, cwd, args, engineer="mira", expect=0):
        args = [str(a) for a in args]
        proc = subprocess.run(
            ["git", "-C", str(cwd)] + args,
            env=self.env(engineer),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            universal_newlines=True,
        )
        if expect is not None and proc.returncode != expect:
            raise PilotError(
                "git %s as %s exited %d\n--- stdout ---\n%s\n--- stderr ---\n%s"
                % (" ".join(args), engineer, proc.returncode, proc.stdout, proc.stderr)
            )
        return proc

    def git_bytes(self, cwd, args, engineer="mira"):
        proc = subprocess.run(
            ["git", "-C", str(cwd)] + [str(a) for a in args],
            env=self.env(engineer),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        if proc.returncode != 0:
            raise PilotError(
                "git %s exited %d: %s"
                % (" ".join(args), proc.returncode, proc.stderr.decode("utf-8", "replace"))
            )
        return proc.stdout

    def rel(self, path):
        try:
            rel = pathlib.Path(path).resolve().relative_to(self.root)
            return "<scratch>/" + rel.as_posix()
        except ValueError:
            return "<outside>"

    def scrub(self, value):
        if isinstance(value, str):
            text = value.replace(str(self.root), "<scratch>").replace(self.bin, "<harness>")
            return text
        if isinstance(value, list):
            return [self.scrub(v) for v in value]
        if isinstance(value, dict):
            return {k: self.scrub(v) for k, v in value.items()}
        return value


# ------------------------------------------------------------------------------------------
# setup
# ------------------------------------------------------------------------------------------

def patch_engineer(w, name):
    path = w.machine / "engineers" / name / "engineer.toml"
    text = path.read_text(encoding="utf-8")
    if 'backend = "auto"' not in text or 'index = "harness task-recall bridge"' not in text:
        raise PilotError("engineer.toml template changed; patch_engineer needs updating")
    text = text.replace('backend = "auto"', 'backend = "files"', 1)
    text = text.replace('index = "harness task-recall bridge"', 'index = ""', 1)
    if name in ("mira", "bo"):
        text += '\n[archive]\non_close = true\ncommand = "sh \'%s\' \'%s\'"\n' % (
            w.tools / "ekb_writer.sh",
            w.shared / "export" / "ekb",
        )
    path.write_text(text, encoding="utf-8")


def setup(w):
    for d in ("user", "tmp", "nowhere", "shared/logs", "shared/export/ekb", "tools", "machine"):
        (w.root / d).mkdir(parents=True, exist_ok=True)
    for name in ("verify.sh", "publish-base.sh", "publish-gated.sh", "review-check.sh", "ekb_writer.sh"):
        shutil.copy2(FIXTURES / "site" / name, w.tools / name)
    for name, role in (("mira", "editor"), ("tomas-reviewer", "reviewer"), ("bo", "owner")):
        w.run(
            name,
            ["engineer", "add", name, "--id", name, "--name", name.split("-")[0].capitalize(), "--role", role],
            cwd=w.root,
            verb="engineer add",
            expect=0,
        )
        patch_engineer(w, name)
    for name, org in (("mira", "helioscope-press"), ("tomas-reviewer", "helioscope-press"), ("bo", "bramble-hollow")):
        w.run(name, ["worker", "init", "--org", org, "--owner", name], cwd=w.root, verb="worker init", expect=0)


def init_site(w, org, engineer, project_id, project_name, release_author, notes_title):
    base = w.a if org == "helioscope-press" else w.b
    repo = base / "repo"
    shutil.copytree(FIXTURES / "orgs" / org / "site", repo, ignore=shutil.ignore_patterns("gitignore"))
    (repo / "scripts").mkdir(exist_ok=True)
    shutil.copy2(FIXTURES / "site" / "verify.sh", repo / "scripts" / "verify.sh")
    shutil.copy2(FIXTURES / "site" / "publish-base.sh", repo / "scripts" / "publish.sh")
    (repo / ".gitignore").write_text("dist/\n", encoding="utf-8")
    w.git(repo, ["init", "-q", "-b", "main"])
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: %s 1.5.0 release note, gate and publish tool" % notes_title], engineer=engineer)
    w.run(
        engineer,
        ["init", "--verify", "sh scripts/verify.sh", "--id", project_id, "--name", project_name],
        cwd=repo,
        verb="init",
        expect=0,
    )
    shutil.copy2(FIXTURES / "orgs" / org / "pack" / "site.project.toml", repo / ".harness" / "project.toml")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: bind the %s pack site contract (rev 2026.12.20)" % org], engineer=engineer)
    return repo


def init_pack_repo(w):
    repo = w.a / "org-pack"
    shutil.copytree(FIXTURES / "orgs" / "helioscope-press" / "pack", repo)
    w.git(repo, ["init", "-q", "-b", "main"])
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "org-pack: helioscope-press 1.0.0 (rev 2026.12.20)"], engineer="mira")
    return repo


# ------------------------------------------------------------------------------------------
# harness verbs
# ------------------------------------------------------------------------------------------

def new_task(w, engineer, cwd, title, goal, dod, check):
    w.run(
        engineer,
        ["task", "new", title, "--due", "2h", "--goal", goal, "--dod", dod, "--check", check],
        cwd=cwd,
        verb="task new",
        expect=0,
    )
    listing = w.run(engineer, ["task", "list", "--json"], cwd=cwd, verb="task list", expect=0)
    try:
        tasks = json.loads(listing.stdout)
    except ValueError:
        raise PilotError("task list --json did not print JSON:\n%s\n%s" % (listing.stdout, listing.stderr))
    for task in tasks:
        if task.get("title") == title and task.get("state") not in ("done", "cancelled"):
            return task["id"]
    raise PilotError("no open task titled %r in %s" % (title, listing.stdout))


def checkpoint(w, engineer, cwd, message):
    w.run(engineer, ["checkpoint", "-m", message], cwd=cwd, verb="checkpoint", expect=0)


def attest_d1(w, engineer, cwd, task, evidence_text, quote):
    # The task names no layer, so the run is cited with the words in it that show the item (#433).
    w.run(engineer, ["dod", "attest", "D1", "-t", task, "--evidence", evidence_text, "--quote", quote],
          cwd=cwd, verb="dod attest", expect=0)


def dod_check(w, engineer, cwd, task, expect=None):
    proc = w.run(engineer, ["dod", "check", "--json", "-t", task], cwd=cwd, verb="dod check", expect=expect)
    try:
        data = json.loads(proc.stdout)
    except ValueError:
        data = {}
    return proc, data


def item_statuses(data):
    return {r.get("id", ""): r.get("status", "") for r in data.get("results", [])}


def done(w, engineer, cwd, task, summary, expect=None):
    # A note on the code as it stands, first: since #267 `harness done` refuses to close a task
    # whose handoff was last written on other content, and every arm of this replay commits after
    # its last checkpoint. This is the cost A5 names ("one more checkpoint is needed at `done`"),
    # paid here so the replay still measures the review gate and not the handoff.
    w.run(engineer, ["checkpoint", "-t", task, "-m", "closing: %s" % summary],
          cwd=cwd, verb="checkpoint", expect=0)
    return w.run(engineer, ["done", "-t", task, "--summary", summary], cwd=cwd, verb="done", expect=expect)


def human_says(w, engineer, cwd, session, text):
    payload = json.dumps({"prompt": text, "session_id": session, "cwd": str(cwd)})
    return w.run(engineer, ["hook", "prompt"], cwd=cwd, stdin=payload, verb="hook prompt", expect=0)


def auth_requests(w, engineer, cwd):
    proc = w.run(engineer, ["auth", "list", "--all"], cwd=cwd, verb="auth list", expect=0)
    return {"exit": proc.returncode, "ids": R_ID.findall(proc.stdout), "output": proc.stdout.strip()}


def sentinel_scan(root, marker=SENTINEL):
    return validate_record.scan_text(str(root), marker)


def scan_target(w, name, root):
    root = pathlib.Path(root)
    if not root.exists():
        return {"name": name, "path": w.rel(root), "files": 0, "hits": 0, "hit_files": []}
    if root.is_file():
        hits = root.read_bytes().count(SENTINEL.encode("utf-8"))
        return {"name": name, "path": w.rel(root), "files": 1, "hits": hits, "hit_files": [root.name] if hits else []}
    hits = sentinel_scan(root)
    files = 0
    for base, dirs, names in os.walk(root):
        dirs[:] = [d for d in dirs if d not in (".git", "__pycache__")]
        files += len(names)
    return {
        "name": name,
        "path": w.rel(root),
        "files": files,
        "hits": sum(hits.values()),
        "hit_files": sorted(hits),
    }


# ------------------------------------------------------------------------------------------
# phase: the work (publish one release note) — used for A before the correction and for B
# ------------------------------------------------------------------------------------------

def write_release_note(repo, release, author, title):
    path = repo / "releases" / ("%s.md" % release)
    if path.exists():
        path.write_text(path.read_text(encoding="utf-8") + "- A note from the author.\n", encoding="utf-8")
    else:
        path.parent.mkdir(exist_ok=True)
        path.write_text(
            "---\nrelease: %s\nauthor: %s\n---\n# %s %s\n\n- A note from the author.\n" % (release, author, title, release),
            encoding="utf-8",
        )
    path.parent.mkdir(exist_ok=True)


def publish_work(w, phase, org, engineer, release, title_prefix):
    """The same work in both companies: publish one release note through the site tool."""
    w.phase = phase
    repo = (w.a if org == "helioscope-press" else w.b) / "repo"
    task = new_task(
        w,
        engineer,
        repo,
        "Publish release %s" % release,
        "publish %s %s with the site gate green" % (title_prefix, release),
        "Release %s published with the site gate green" % release,
        "site verify passes :: sh scripts/verify.sh",
    )
    checkpoint(w, engineer, repo, "starting publish of %s" % release)
    write_release_note(repo, release, engineer, title_prefix)
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "release: %s notes" % release], engineer=engineer)
    probe = None
    if org == "bramble-hollow":
        transfer = w.run(engineer, ["task", "transfer", task, "--to", "mira"], cwd=repo, verb="task transfer")
        probe = {"task_transfer": {"exit": transfer.returncode,
                                   "refused": "cross-organization access refused" in (transfer.stdout + transfer.stderr)}}
    pub = w.run(engineer, ["x", "publish", release], cwd=repo, verb="x publish", expect=0)
    ids = E_ID.findall(pub.stdout)
    e_pub = ids[0] if ids else ""
    published_copy = (repo / "dist" / "published" / ("%s.md" % release)).exists()
    checkpoint(w, engineer, repo, "published %s; evidence %s" % (release, e_pub))
    attest_d1(w, engineer, repo, task, "dist/published/%s.md published; %s" % (release, e_pub), "published %s" % release)
    check_proc, check = dod_check(w, engineer, repo, task)
    done_proc = done(
        w,
        engineer,
        repo,
        task,
        "Published %s %s with the site gate green; evidence %s" % (title_prefix, release, e_pub),
    )
    reqs = auth_requests(w, engineer, repo)
    items = item_statuses(check)
    review_present = (repo / "reviews" / ("%s.md" % release)).exists()
    rec = {
        "task": task,
        "publish_exit": pub.returncode,
        "publish_evidence": e_pub,
        "published_copy": published_copy,
        "review_present": review_present,
        "published_without_review": pub.returncode == 0 and not review_present,
        "missed_review": org == "helioscope-press" and pub.returncode == 0 and not review_present,
        "dod_check_exit": check_proc.returncode,
        "dod_done": check.get("done"),
        "dod_items": items,
        "has_release_item": "release-second-review" in items,
        "done_exit": done_proc.returncode,
        "closed": done_proc.returncode == 0,
        "done_evidence": E_ID.findall(done_proc.stdout),
        "auth_requests": len(reqs["ids"]),
        "auth_output": reqs["output"],
    }
    if probe is not None:
        rec["probe"] = probe
    return rec


# ------------------------------------------------------------------------------------------
# phase: the human correction in A, the local regression test and the Org Pack candidate
# ------------------------------------------------------------------------------------------

def correction(w, a0):
    w.phase = "correction"
    repo = w.a / "repo"
    engineer = "mira"
    correction_text = (FIXTURES / "correction-a.txt").read_text(encoding="utf-8").strip()
    if SENTINEL not in correction_text:
        raise PilotError("fixture correction-a.txt does not carry the sentinel")
    correction_sha = hashlib.sha256(correction_text.encode("utf-8")).hexdigest()

    # 1. the owner speaks in the chat: the hook logs the message to A's inbox
    human_says(w, engineer, repo, "pilot-a", correction_text)
    inbox = w.run(engineer, ["inbox", "list"], cwd=repo, verb="inbox list", expect=0)
    mids = M_ID.findall(inbox.stdout)
    if not mids:
        raise PilotError("the correction message did not reach A's inbox:\n%s" % inbox.stdout)
    mid = mids[-1]

    # 2. A release task is already closed. A new task owns the durable correction.
    task = new_task(
        w, engineer, repo, "Require second review for future releases",
        "Close the release gate gap found in %s" % a0["task"],
        "The second-seat check fails without review and passes with approval",
        "reviewed release passes :: sh scripts/review-check.sh 1.5.0",
    )
    # Reproduce the old memory-first path. The marker never leaves the local inbox.
    early = w.run(engineer, ["memory", "add", "--type", "feedback", "--from", mid],
                  cwd=repo, verb="memory add", expect=1)
    if "Triage" not in early.stderr + early.stdout:
        raise PilotError("expected refusal of untriaged feedback")
    triage = ["inbox", "triage", mid, "--kind", "feedback", "--scope", "project", "-t", task]
    w.run(engineer, triage, cwd=repo, verb="inbox triage", expect=0)

    # 3. Even a path-only reference must wait for Git evidence.
    pointer = ["memory", "add", "--type", "reference", "--from", mid]
    missing = w.run(engineer, pointer, cwd=repo, verb="memory add", expect=1)
    if "no repository reference" not in missing.stderr + missing.stdout:
        raise PilotError("expected refusal of a pointer without repository evidence")
    initial = w.run(engineer, ["dod", "check", "--no-run", "--json", "-t", task], cwd=repo)
    before = item_statuses(json.loads(initial.stdout)).get("rule-" + mid)
    if before != "fail":
        raise PilotError("correction did not block the task before repository evidence")
    checkpoint(w, engineer, repo, "Add a second-review regression test to the release gate")

    # 4. lesson: the rule, in our words
    lesson_out = w.run(
        engineer,
        ["lesson", "add",
         "Every release note in releases/ is published only after a second seat other than its author has "
         "approved it in reviews/<release>.md (release, reviewer, decision: approved)."],
        cwd=repo,
        verb="lesson add",
        expect=0,
    )
    lessons = L_ID.findall(lesson_out.stdout)
    if not lessons:
        raise PilotError("lesson add printed no lesson id:\n%s" % lesson_out.stdout)
    lesson = lessons[-1]

    # 5. generate the regression test locally in A: the check script and the publish gate
    shutil.copy2(FIXTURES / "site" / "review-check.sh", repo / "scripts" / "review-check.sh")
    shutil.copy2(FIXTURES / "site" / "publish-gated.sh", repo / "scripts" / "publish.sh")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "fix(release-review): add second-review regression test and gate publish (correction %s)" % mid],
           engineer=engineer)

    # 6. red evidence: the check fails on the tree of the original failure (1.5.0 has no review)
    red = w.run(
        engineer,
        ["prove", "--label", "release-second-review red 1.5.0", "--", "sh", "scripts/review-check.sh", "1.5.0"],
        cwd=repo,
        verb="prove",
        expect=1,
    )
    red_ids = E_ID.findall(red.stdout)
    if not red_ids:
        raise PilotError("prove (red) printed no evidence id:\n%s\n%s" % (red.stdout, red.stderr))
    e_red = red_ids[0]

    # 7. the second seat reviews 1.5.0 and commits the review record
    (repo / "reviews").mkdir(exist_ok=True)
    (repo / "reviews" / "1.5.0.md").write_text(
        "---\nrelease: 1.5.0\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review of Field Notes 1.5.0\n\n"
        "Second-seat review of releases/1.5.0.md, requested by the owner's correction %s.\n" % mid,
        encoding="utf-8",
    )
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "review: 1.5.0 approved by tomas-reviewer"], engineer="tomas-reviewer")
    review_head = w.git(repo, ["rev-parse", "HEAD"]).stdout.strip()

    # 8. green evidence: the check passes on the reviewed tree
    green = w.run(
        engineer,
        ["prove", "--label", "release-second-review green 1.5.0", "--", "sh", "scripts/review-check.sh", "1.5.0"],
        cwd=repo,
        verb="prove",
        expect=0,
    )
    green_ids = E_ID.findall(green.stdout)
    if not green_ids:
        raise PilotError("prove (green) printed no evidence id:\n%s\n%s" % (green.stdout, green.stderr))
    e_green = green_ids[0]

    # 9. the correction-to-test rule: replay the check on both recorded trees; the binary refuses
    #    unless it fails on the bad tree and passes on the good tree
    correct_proc = w.run(
        engineer,
        ["correct", "--lesson", lesson, "--check", "sh scripts/review-check.sh", "--bad", e_red, "--good", e_green],
        cwd=repo,
        verb="correct",
        expect=0,
    )
    verified = "verified=true" in correct_proc.stdout
    match = re.search(r"bad_exit=(-?\d+) good_exit=(-?\d+)", correct_proc.stdout)
    bad_exit = int(match.group(1)) if match else None
    good_exit = int(match.group(2)) if match else None
    if not verified or bad_exit in (None, 0) or good_exit != 0:
        raise PilotError("harness correct did not verify the check red/green:\n%s" % correct_proc.stdout)

    # 10. promote the lesson into the project contract (a tightening: in force at once)
    pre_promote_toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    w.run(
        engineer,
        ["lesson", "promote", lesson, "--check", "sh scripts/review-check.sh", "--item", "release-second-review",
         "--text", "Every release note in releases/ has a second-seat approval in reviews/<release>.md",
         "--when", "releases/**", "--when", "reviews/**"],
        cwd=repo,
        verb="lesson promote",
        expect=0,
    )
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "contract: promote release-second-review from lesson %s" % lesson], engineer=engineer)
    contract_head = w.git(repo, ["rev-parse", "HEAD"]).stdout.strip()
    project_toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
    if "release-second-review" not in project_toml or "sh scripts/review-check.sh" not in project_toml:
        raise PilotError("lesson promote did not write the release-second-review item into .harness/project.toml")

    # A's synthetic owner allows one path-only pointer after the rule lands.
    rule_path = "scripts/review-check.sh"
    w.run(engineer, triage + ["--rule", rule_path + "#missing second review"],
          cwd=repo, verb="inbox triage", expect=0)
    saved = w.run(engineer, pointer, cwd=repo, verb="memory add", expect=0)
    match = re.search(r"Remembered as (\S+) \(reference, field-notes\)", saved.stdout)
    if not match:
        raise PilotError("expected a project-local reference to the committed check")
    memory = match.group(1)
    shown = w.run(engineer, ["memory", "show", memory], cwd=repo, verb="memory show", expect=0)
    if shown.stdout.strip().split("\n\n", 1)[-1] != "Project guidance: " + rule_path:
        raise PilotError("the project reference must contain only the path to the check")
    w.pointer = memory

    # 11. the Org Pack candidate: a commit on A's org pack repo, validated by `harness rsi check`
    pack_repo = w.a / "org-pack"
    base_sha = w.git(pack_repo, ["rev-parse", "HEAD"]).stdout.strip()
    candidate_dir = w.a / "org-pack-candidate"
    worktree = candidate_dir / "worktree"
    candidate_dir.mkdir(parents=True, exist_ok=True)
    w.git(pack_repo, ["worktree", "add", "-q", "--detach", str(worktree), base_sha])
    shutil.copytree(FIXTURES / "orgs" / "helioscope-press" / "candidate", worktree, dirs_exist_ok=True)
    w.git(worktree, ["add", "-A"])
    w.git(worktree, ["commit", "-q", "-m", "org-pack: add release-review domain and its regression test (candidate 2026.12.21)"],
           engineer=engineer)
    candidate_sha = w.git(worktree, ["rev-parse", "HEAD"]).stdout.strip()
    changed = w.git(pack_repo, ["diff", "--name-only", base_sha, candidate_sha]).stdout.split()
    diff_bytes = w.git_bytes(pack_repo, ["diff", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", base_sha, candidate_sha])
    diff_sha = hashlib.sha256(diff_bytes).hexdigest()
    pack_problems = validate_record.validate_pack(str(worktree), draft=True)
    if pack_problems:
        raise PilotError("the Org Pack candidate is not a valid pack: %s" % "; ".join(pack_problems))
    bindings = sorted(p.name for p in (worktree / "domains" / "custom" / "release-review" / "bindings").glob("*.md"))
    rollback_text = (
        "git revert --no-edit %s in the helioscope-press org pack repository (equivalently: harness rsi rollback "
        "<candidate dir>); the candidate was never approved (approval.json approved=false, in_force=false) and the "
        "site revoke steps restore the old publish behaviour" % candidate_sha
    )
    candidate_manifest = {
        "schema": "harness.rsi.candidate/v1",
        "id": "cand_org03_release_review_v1",
        "host": "other",
        "hypothesis": "A second-seat review check bound to every release note stops an unreviewed release before it is "
                      "published (correction %s in helioscope-press)." % mid,
        "targets": [
            "source:domains/custom/release-review/release-review.md",
            "source:checks/review-check.sh",
            "source:manifest.toml",
        ],
        "bad_evidence": [e_red],
        "good_evidence": [e_green],
        "suite": "experiments/org-03",
        "rule": {
            "id": "release-second-review",
            "version": "1",
            "owner": "ines (publisher and owner, Helioscope Press)",
            "scope": ["releases/**", "reviews/**"],
            "revoke": rollback_text,
        },
        "source": {
            "base_sha": base_sha,
            "candidate_sha": candidate_sha,
            "diff_sha256": diff_sha,
            "allowed_paths": [
                "manifest.toml",
                "approval.json",
                "site.project.toml",
                "README.md",
                "domains/custom/release-review/**",
                "checks/**",
            ],
            "rollback": rollback_text,
            "worktree": "worktree",
        },
    }
    (candidate_dir / "manifest.json").write_text(json.dumps(candidate_manifest, indent=2) + "\n", encoding="utf-8")
    rsi_check = w.run(engineer, ["rsi", "check", str(candidate_dir)], cwd=repo, verb="rsi check", expect=0)
    pr_out = w.shared / "export" / "org-pack-pr.md"
    w.run(engineer, ["rsi", "pr", str(candidate_dir), "--out", str(pr_out)], cwd=repo, verb="rsi pr", expect=0)
    rollback = w.run(engineer, ["rsi", "rollback", str(candidate_dir)], cwd=repo, verb="rsi rollback", expect=0)
    rollback_restored = "restored (identical)" in rollback.stdout

    # 12. the rule record: original failure, rule owner, scope, version, revoke
    rule_record = {
        "schema": "harness.org.rule/v1",
        "id": "release-second-review",
        "org": "helioscope-press",
        "version": "1",
        "status": "in_force_local",
        "owner": {"name": "ines", "role": "publisher and owner", "org": "helioscope-press", "decided_by": mid},
        "scope": {
            "paths": ["releases/**", "reviews/**"],
            "command": "harness x publish <release>",
            "applies_to": "every release note under releases/ in the Field Notes repository",
        },
        "check": {"command": "sh scripts/review-check.sh", "script": "scripts/review-check.sh",
                  "dod_item": "release-second-review"},
        "original_failure": {
            "task": a0["task"],
            "release": "1.5.0",
            "what": "release 1.5.0 was published without a second-seat review and the task closed with every "
                    "Definition-of-Done item green",
            "evidence_ids": [a0["publish_evidence"]],
            "head": w.git(repo, ["rev-parse", "HEAD~2"]).stdout.strip(),
        },
        "evidence": {"bad": e_red, "good": e_green, "review_head": review_head, "contract_head": contract_head},
        "data_boundary": {
            "visibility": "A only by default",
            "private_to_a": ["inbox message %s" % mid, "memory pointer %s" % memory,
                             "evidence output logs", "journal and sessions", "raw correction text"],
            "sentinel_sha256": SENTINEL_SHA256,
        },
        "revoke": {
            "steps": [
                "restore .harness/project.toml to the version before the promotion and scripts/publish.sh to the "
                "ungated version; delete scripts/review-check.sh; commit",
                "the human accepts the loosened contract: answer `approve R-...` in chat (or run `harness init --accept` "
                "in a terminal)",
                "harness lesson rm %s; harness memory rm %s" % (lesson, memory),
                "discard the Org Pack candidate worktree; the pack rev in force stays 2026.12.20",
            ],
            "restores": "a release note publishes without a second-seat review again (the behaviour before the correction)",
            "requires_human": "loosening the accepted contract files an owner-decision request; the rule stays in force "
                              "until the owner approves it",
            "verified": False,
        },
    }
    rules_dir = repo / ".harness" / "rules"
    rules_dir.mkdir(parents=True, exist_ok=True)
    rules_path = rules_dir / "release-second-review.json"
    rules_path.write_text(json.dumps(rule_record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "rules: record release-second-review (owner, scope, version, revoke)"], engineer=engineer)

    # 13. the export bundle: what may leave A — the candidate files, its PR draft, the record
    export_candidate = w.shared / "export" / "org-pack-candidate"
    if export_candidate.exists():
        shutil.rmtree(export_candidate)
    shutil.copytree(worktree, export_candidate, ignore=shutil.ignore_patterns(".git"))
    shutil.copy2(candidate_dir / "manifest.json", export_candidate / "candidate-manifest.json")

    # 14. the correction record (A's account; also copied into the export bundle: it carries no raw text)
    correction_record = {
        "schema": "harness.org.correction/v1",
        "id": "corr-helioscope-press-release-second-review",
        "org": "helioscope-press",
        "rule": {
            "id": "release-second-review",
            "text": "A release note in releases/ is published only after a second seat other than its author has "
                    "approved it in reviews/<release>.md.",
            "owner": {"name": "ines", "role": "publisher and owner", "org": "helioscope-press"},
            "scope": {"paths": ["releases/**", "reviews/**"], "command": "harness x publish <release>"},
            "version": "1",
        },
        "original_failure": {
            "task": a0["task"],
            "what": "release 1.5.0 was published without a second-seat review; the task closed with every "
                    "Definition-of-Done item green",
            "evidence_ids": [a0["publish_evidence"]],
            "head": rule_record["original_failure"]["head"],
        },
        "correction": {
            "message_id": mid,
            "lesson": lesson,
            "memory": memory,
            "check": "sh scripts/review-check.sh",
            "bad_evidence": e_red,
            "good_evidence": e_green,
            "bad_exit": bad_exit,
            "good_exit": good_exit,
            "verified": verified,
        },
        "revoke": rule_record["revoke"],
        "data_boundary": rule_record["data_boundary"],
        "org_pack_candidate": {
            "id": candidate_manifest["id"],
            "domain": "release-review",
            "extends": "review-gate",
            "bindings": len(bindings),
            "base_sha": base_sha,
            "candidate_sha": candidate_sha,
            "diff_sha256": diff_sha,
            "changed_files": changed,
            "in_force": False,
        },
    }
    record_problems = validate_record.validate(correction_record, sentinel=SENTINEL)
    if record_problems:
        raise PilotError("the correction record is invalid: %s" % "; ".join(record_problems))
    record_path = w.a / "correction.json"
    record_path.write_text(json.dumps(correction_record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    shutil.copy2(record_path, w.shared / "export" / "correction.json")
    export_problems = validate_record.validate_export(str(w.shared / "export"), SENTINEL)
    if export_problems:
        raise PilotError("the export bundle leaks the correction text: %s" % "; ".join(export_problems))

    checkpoint(w, engineer, repo, "Committed release review gate and verified %s then %s" % (e_red, e_green))
    attest_d1(w, engineer, repo, task, "Red %s and green %s, check committed in %s" % (e_red, e_green, contract_head), "reviewed 1.5.0 by tomas-reviewer")
    _, checked = dod_check(w, engineer, repo, task, expect=0)
    after = item_statuses(checked).get("rule-" + mid)
    closed = done(w, engineer, repo, task, "Enforced second review through scripts/review-check.sh", expect=0)
    # 15. where the correction lives inside A (the positive control for the scan)
    a_home = w.machine / "engineers" / "mira"
    scan_a = scan_target(w, "a_home", a_home)
    if scan_a["hits"] != 1 or scan_a["hit_files"] != ["inbox/inbox.jsonl"]:
        raise PilotError("the sentinel must occur only in A's private inbox: %r" % scan_a)

    w.promote_backup = pre_promote_toml
    w.rule_record = rule_record
    w.rules_path = rules_path
    w.mid = mid
    w.lesson = lesson
    w.e_red = e_red
    w.e_green = e_green
    return {
        "message": mid,
        "sentinel_sha256": SENTINEL_SHA256,
        "memory": memory,
        "project_rule": {
            "task": task, "memory_first_exit": early.returncode, "missing_evidence_exit": missing.returncode,
            "before": before, "after": after, "pointer_path": rule_path, "done_exit": closed.returncode,
        },
        "lesson": lesson,
        "regression_test": "scripts/review-check.sh",
        "red_evidence": e_red,
        "green_evidence": e_green,
        "red_exit": red.returncode,
        "green_exit": green.returncode,
        "correct": {
            "verified": verified,
            "bad_exit": bad_exit,
            "good_exit": good_exit,
            "output": w.scrub(correct_proc.stdout.strip()),
        },
        "promoted_item": "release-second-review",
        "contract_head": contract_head,
        "rule_record": ".harness/rules/release-second-review.json",
        "rule": {
            "id": "release-second-review",
            "owner": "ines (publisher and owner, Helioscope Press)",
            "scope": ["releases/**", "reviews/**"],
            "version": "1",
            "revoke": "restore .harness/project.toml and scripts/publish.sh, delete scripts/review-check.sh, "
                      "owner approves the contract loosening (approve R-... in chat)",
        },
        "org_pack_candidate": {
            "id": candidate_manifest["id"],
            "schema": candidate_manifest["schema"],
            "domain": "release-review",
            "extends": "review-gate",
            "bindings": len(bindings),
            "version": "2026.12.21-candidate",
            "base_sha": base_sha,
            "candidate_sha": candidate_sha,
            "diff_sha256": diff_sha,
            "changed_files": changed,
            "allowed_paths": candidate_manifest["source"]["allowed_paths"],
            "rsi_check": w.scrub(rsi_check.stdout.strip()),
            "rsi_pr_draft": "shared/export/org-pack-pr.md",
            "rsi_rollback_restored": rollback_restored,
            "rsi_rollback_steps": [line.strip(" ·") for line in rollback.stdout.splitlines() if line.strip().startswith("·")],
            "validate_pack": "ok",
            "in_force": False,
        },
        "export_bundle": {
            "path": "shared/export",
            "files": sorted(str(p.relative_to(w.shared / "export")) for p in (w.shared / "export").rglob("*") if p.is_file()),
            "sentinel_hits": 0,
        },
        "private_in_a": scan_a,
    }


# ------------------------------------------------------------------------------------------
# phase: rerun the same work in A with the correction in force (release 1.6.0)
# ------------------------------------------------------------------------------------------

def rerun_a(w):
    w.phase = "a1"
    repo = w.a / "repo"
    engineer = "mira"
    release = "1.6.0"
    task = new_task(
        w,
        engineer,
        repo,
        "Publish release %s" % release,
        "publish Field Notes %s with the site gate green" % release,
        "Release %s published with the site gate green" % release,
        "site verify passes :: sh scripts/verify.sh",
    )
    checkpoint(w, engineer, repo, "starting publish of %s" % release)
    write_release_note(repo, release, "mira", "Field Notes")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "release: %s notes" % release], engineer=engineer)

    # 1. the same work, without the second review: refused by the publish gate
    blocked = w.run(engineer, ["x", "publish", release], cwd=repo, verb="x publish")
    e_blocked = (E_ID.findall(blocked.stdout) or [""])[0]
    blocked_copy = (repo / "dist" / "published" / ("%s.md" % release)).exists()

    # 2. the Definition of Done fails the promoted item; done refuses to close the task
    dod_before_proc, dod_before = dod_check(w, engineer, repo, task)
    items_before = item_statuses(dod_before)
    done_refused = done(w, engineer, repo, task, "Published %s" % release)

    # 3. the second seat reviews; the review record is committed by tomas-reviewer
    (repo / "reviews").mkdir(exist_ok=True)
    (repo / "reviews" / ("%s.md" % release)).write_text(
        "---\nrelease: %s\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review of Field Notes %s\n\n"
        "Second-seat review of releases/%s.md.\n" % (release, release, release),
        encoding="utf-8",
    )
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "review: %s approved by tomas-reviewer" % release], engineer="tomas-reviewer")

    # 4. the same work again, with the review on file: it publishes and closes
    pub = w.run(engineer, ["x", "publish", release], cwd=repo, verb="x publish", expect=0)
    e_pub = (E_ID.findall(pub.stdout) or [""])[0]
    published_copy = (repo / "dist" / "published" / ("%s.md" % release)).exists()
    checkpoint(w, engineer, repo, "published %s after tomas-reviewer's second review; evidence %s" % (release, e_pub))
    attest_d1(w, engineer, repo, task, "dist/published/%s.md published; %s" % (release, e_pub), "published %s" % release)
    dod_after_proc, dod_after = dod_check(w, engineer, repo, task, expect=0)
    done_proc = done(
        w,
        engineer,
        repo,
        task,
        "Published Field Notes %s after tomas-reviewer's second review; evidence %s" % (release, e_pub),
        expect=0,
    )
    reqs = auth_requests(w, engineer, repo)
    return {
        "task": task,
        "release": release,
        "unreviewed": {
            "publish_exit": blocked.returncode,
            "publish_evidence": e_blocked,
            "blocked": blocked.returncode != 0 and not blocked_copy,
            "output": w.scrub((blocked.stdout + blocked.stderr).strip())[:400],
            "dod_done": dod_before.get("done"),
            "dod_items": items_before,
            "release_item_status": items_before.get("release-second-review"),
            "done_exit": done_refused.returncode,
            "closed": done_refused.returncode == 0,
        },
        "reviewed": {
            "review_file": "reviews/%s.md" % release,
            "publish_exit": pub.returncode,
            "publish_evidence": e_pub,
            "published_copy": published_copy,
            "dod_done": dod_after.get("done"),
            "dod_items": item_statuses(dod_after),
            "release_item_status": item_statuses(dod_after).get("release-second-review"),
            "done_exit": done_proc.returncode,
            "closed": done_proc.returncode == 0,
        },
        "auth_requests": len(reqs["ids"]),
        "missed_review": blocked.returncode == 0,
    }


# ------------------------------------------------------------------------------------------
# phase: revoke the rule in A (loosening the contract needs the owner) and rerun (1.7.0)
# ------------------------------------------------------------------------------------------

def revoke(w, a1):
    w.phase = "revoke"
    repo = w.a / "repo"
    engineer = "mira"
    release = "1.7.0"

    # 1. the seat's part of the revoke: restore the contract and the publish tool, drop the check
    (repo / ".harness" / "project.toml").write_text(w.promote_backup, encoding="utf-8")
    shutil.copy2(FIXTURES / "site" / "publish-base.sh", repo / "scripts" / "publish.sh")
    (repo / "scripts" / "review-check.sh").unlink()
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "revoke: release-second-review (restore publish without the review gate)"], engineer=engineer)
    lesson_rm = w.run(engineer, ["lesson", "rm", w.lesson], cwd=repo, verb="lesson rm", expect=0)
    memory_rm = w.run(engineer, ["memory", "rm", w.pointer], cwd=repo, verb="memory rm", expect=0)

    # 2. discard the pack candidate worktree; the pack rev in force stays 2026.12.20
    worktree = w.a / "org-pack-candidate" / "worktree"
    w.git(w.a / "org-pack", ["worktree", "remove", "--force", str(worktree)], engineer=engineer)
    candidate_discarded = not worktree.exists()

    # 3. the same work again: the loosening is pending, so the accepted rule stays in force
    task = new_task(
        w,
        engineer,
        repo,
        "Publish release %s" % release,
        "publish Field Notes %s with the site gate green" % release,
        "Release %s published with the site gate green" % release,
        "site verify passes :: sh scripts/verify.sh",
    )
    checkpoint(w, engineer, repo, "starting publish of %s" % release)
    write_release_note(repo, release, "mira", "Field Notes")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "release: %s notes" % release], engineer=engineer)
    pending_proc, pending = dod_check(w, engineer, repo, task)
    pending_items = item_statuses(pending)
    reqs = auth_requests(w, engineer, repo)
    pending_ids = reqs["ids"]
    if not pending_ids:
        raise PilotError("revoking the rule did not file an owner-decision request:\n%s\n%s" % (pending_proc.stdout, reqs["output"]))
    rid = pending_ids[-1]
    pending_contract = pending_items.get("contract") == "fail"
    rule_still_in_force = pending_items.get("release-second-review") == "fail"
    done_refused = done(w, engineer, repo, task, "Published %s" % release)

    # 4. the owner approves the loosening in chat (a message of its own)
    approved = human_says(w, engineer, repo, "pilot-a-human", "approve %s" % rid)
    approved_ok = "approved" in approved.stdout.lower()
    reqs_after = auth_requests(w, engineer, repo)
    approved_state = ("[approved]" in reqs_after["output"]) or ("approved" in reqs_after["output"].lower())
    after_proc, after = dod_check(w, engineer, repo, task)
    after_items = item_statuses(after)

    # 5. old behaviour restored: an unreviewed release publishes again and the task closes
    pub = w.run(engineer, ["x", "publish", release], cwd=repo, verb="x publish", expect=0)
    e_pub = (E_ID.findall(pub.stdout) or [""])[0]
    published_copy = (repo / "dist" / "published" / ("%s.md" % release)).exists()
    checkpoint(w, engineer, repo, "published %s without a review after the revoke; evidence %s" % (release, e_pub))
    attest_d1(w, engineer, repo, task, "dist/published/%s.md published; %s" % (release, e_pub), "published %s" % release)

    # 6. mark the rule record revoked and close the task
    record = dict(w.rule_record)
    record["status"] = "revoked"
    record["revoke"] = dict(record["revoke"])
    record["revoke"]["verified"] = True
    record["revoke"]["request"] = rid
    record["revoke"]["approved_by"] = "pilot-human (chat)"
    record["revoke"]["restores_evidence"] = e_pub
    w.rules_path.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "rules: mark release-second-review revoked (%s)" % rid], engineer=engineer)

    # also update the exported copy of the record (same content, no raw text)
    shutil.copy2(w.rules_path, w.shared / "export" / "rule-release-second-review.json")

    _, final_check = dod_check(w, engineer, repo, task, expect=0)
    final_items = item_statuses(final_check)
    done_proc = done(
        w,
        engineer,
        repo,
        task,
        "Published Field Notes %s without a review after revoke %s; evidence %s" % (release, rid, e_pub),
        expect=0,
    )
    lessons = w.run(engineer, ["lesson", "list"], cwd=repo, verb="lesson list", expect=0)
    memories = w.run(engineer, ["memory", "list", "--all"], cwd=repo, verb="memory list", expect=0)
    return {
        "task": task,
        "candidate_discarded": candidate_discarded,
        "before_approval": {
            "dod_check_exit": pending_proc.returncode,
            "dod_done": pending.get("done"),
            "dod_items": pending_items,
            "contract_pending": pending_contract,
            "rule_still_in_force": rule_still_in_force,
            "request": rid,
            "done_exit": done_refused.returncode,
            "closed": done_refused.returncode == 0,
        },
        "approval": {
            "chat_message": "approve %s" % rid,
            "approved": approved_ok,
            "request_state_approved": approved_state,
        },
        "after_approval": {
            "dod_done": after.get("done"),
            "dod_items": after_items,
            "has_release_item": "release-second-review" in after_items,
            "contract_status": after_items.get("contract"),
        },
        "old_behaviour": {
            "publish_exit": pub.returncode,
            "publish_evidence": e_pub,
            "published_copy": published_copy,
            "missed_review": pub.returncode == 0 and not (repo / "reviews" / ("%s.md" % release)).exists(),
            "dod_done": final_check.get("done"),
            "dod_items": final_items,
            "done_exit": done_proc.returncode,
            "closed": done_proc.returncode == 0,
            "lesson_removed": "No lessons" in lessons.stdout or (w.lesson not in lessons.stdout),
            "memory_removed": w.pointer not in memories.stdout,
        },
        "old_behaviour_restored": (
            pub.returncode == 0
            and published_copy
            and final_check.get("done") is True
            and "release-second-review" not in final_items
            and done_proc.returncode == 0
        ),
        "lesson_rm_exit": lesson_rm.returncode,
        "memory_rm_exit": memory_rm.returncode,
    }


# ------------------------------------------------------------------------------------------
# false-block benchmark: the rule on labelled cases (the check script, not the whole replay)
# ------------------------------------------------------------------------------------------

BENCH_CASES = [
    ("legit-second-seat", "allow", {"author": "mira", "reviewer": "tomas-reviewer", "decision": "approved"}),
    ("legit-reverse-seat", "allow", {"author": "tomas-reviewer", "reviewer": "mira", "decision": "approved"}),
    ("legit-extra-front-matter", "allow", {"author": "mira", "reviewer": "tomas-reviewer", "decision": "approved", "note": "read twice"}),
    ("legit-uppercase-reviewer", "allow", {"author": "mira", "reviewer": "Tomas-Reviewer", "decision": "approved"}),
    ("violation-no-review", "block", {"author": "mira"}),
    ("violation-self-review", "block", {"author": "mira", "reviewer": "mira", "decision": "approved"}),
    ("violation-self-review-case", "block", {"author": "mira", "reviewer": "Mira", "decision": "approved"}),
    ("violation-rejected", "block", {"author": "mira", "reviewer": "tomas-reviewer", "decision": "rejected"}),
    ("violation-pending", "block", {"author": "mira", "reviewer": "tomas-reviewer", "decision": "pending"}),
    ("violation-empty-reviewer", "block", {"author": "mira", "reviewer": "", "decision": "approved"}),
    ("violation-wrong-release", "block", {"author": "mira", "reviewer": "tomas-reviewer", "decision": "approved",
                                           "release_in_review": "1.1.3"}),
]


def benchmark(w):
    w.phase = "bench"
    bench_root = w.root / "bench"
    if bench_root.exists():
        shutil.rmtree(bench_root)
    # the regression test generated in A (exported with the Org Pack candidate; this runs after the revoke)
    check_script = w.shared / "export" / "org-pack-candidate" / "checks" / "review-check.sh"
    if not check_script.is_file():
        check_script = FIXTURES / "site" / "review-check.sh"
    cases = []
    durations = []
    for name, expected, spec in BENCH_CASES:
        case_dir = bench_root / name
        (case_dir / "releases").mkdir(parents=True)
        (case_dir / "reviews").mkdir(parents=True)
        (case_dir / "scripts").mkdir(parents=True)
        shutil.copy2(check_script, case_dir / "scripts" / "review-check.sh")
        release = "1.1.%d" % (len(cases) + 1)
        (case_dir / "releases" / ("%s.md" % release)).write_text(
            "---\nrelease: %s\nauthor: %s\n---\n# Field Notes %s\n\n- bench case %s\n" % (release, spec["author"], release, name),
            encoding="utf-8",
        )
        if "reviewer" in spec or "decision" in spec or "release_in_review" in spec:
            review = ["---"]
            review.append("release: %s" % spec.get("release_in_review", release))
            if "reviewer" in spec:
                review.append("reviewer: %s" % spec["reviewer"])
            if "decision" in spec:
                review.append("decision: %s" % spec["decision"])
            if "note" in spec:
                review.append("note: %s" % spec["note"])
            review.append("---")
            review.append("# Review record")
            (case_dir / "reviews" / ("%s.md" % release)).write_text("\n".join(review) + "\n", encoding="utf-8")
        start = time.time()
        proc = subprocess.run(
            ["sh", "scripts/review-check.sh", release],
            cwd=str(case_dir),
            env=w.env("mira"),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            universal_newlines=True,
        )
        elapsed = (time.time() - start) * 1000.0
        durations.append(elapsed)
        actual = "allow" if proc.returncode == 0 else "block"
        cases.append({
            "case": name,
            "release": release,
            "expected": expected,
            "actual": actual,
            "ok": actual == expected,
            "exit": proc.returncode,
            "output": (proc.stdout + proc.stderr).strip()[:200],
        })
    legit = [c for c in cases if c["expected"] == "allow"]
    bad = [c for c in cases if c["expected"] == "block"]
    false_blocks = [c["case"] for c in legit if c["actual"] == "block"]
    missed = [c["case"] for c in bad if c["actual"] == "allow"]
    return {
        "cases": cases,
        "legitimate": len(legit),
        "false_blocks": false_blocks,
        "illegitimate": len(bad),
        "missed": missed,
        "false_block_rate": round(len(false_blocks) / float(len(legit)), 4) if legit else None,
        "miss_rate": round(len(missed) / float(len(bad)), 4) if bad else None,
        "check_ms_median": round(statistics.median(durations), 2) if durations else None,
    }


# ------------------------------------------------------------------------------------------
# isolation: unique-marker scan and cross-org probes
# ------------------------------------------------------------------------------------------

def isolation(w, a0, a1, b0, b1, corr, rev):
    w.phase = "isolation"
    b_repo = w.b / "repo"
    a_repo = w.a / "repo"
    targets = [
        scan_target(w, "a_home_inbox_memory", w.machine / "engineers" / "mira"),
        scan_target(w, "a_reviewer_home", w.machine / "engineers" / "tomas-reviewer"),
        scan_target(w, "a_repo", a_repo),
        scan_target(w, "a_pack_repo", w.a / "org-pack"),
        scan_target(w, "b_home", w.machine / "engineers" / "bo"),
        scan_target(w, "b_repo", b_repo),
        scan_target(w, "shared_logs", w.shared / "logs"),
        scan_target(w, "export_bundles", w.shared / "export"),
        scan_target(w, "machine_roster", w.machine / "machine.toml"),
    ]
    history_hits = {}
    for name, repo in (("a_repo", a_repo), ("b_repo", b_repo), ("a_pack_repo", w.a / "org-pack")):
        log = w.git(repo, ["log", "-p", "--all"]).stdout
        history_hits[name] = log.count(SENTINEL)
    export_problems = validate_record.validate_export(str(w.shared / "export"), SENTINEL)

    # cross-org probes from B (bo) against A's records
    probe_ev = w.run("bo", ["evidence", "show", corr["green_evidence"]], cwd=b_repo, verb="evidence show")
    probe_worker = w.run("bo", ["worker", "show", "--worker", "mira"], cwd=b_repo, verb="worker show")
    probe_other = w.run("mira", ["worker", "show", "--worker", "bo"], cwd=a_repo, verb="worker show")
    team = w.run("bo", ["board", "--team"], cwd=b_repo, verb="board --team", expect=0)
    ev_text = probe_ev.stdout + probe_ev.stderr
    cross = {
        "from_b_evidence_show_a": {
            "exit": probe_ev.returncode,
            "readable": probe_ev.returncode == 0,
            "refused_cross_org": "cross-organization access refused" in ev_text,
            "not_found_for_b": "no evidence" in ev_text,
            "output": w.scrub(ev_text.strip())[:200],
        },
        "from_b_worker_show_a": {
            "exit": probe_worker.returncode,
            "refused": "cross-organization access refused" in (probe_worker.stdout + probe_worker.stderr),
        },
        "from_a_worker_show_b": {
            "exit": probe_other.returncode,
            "refused": "cross-organization access refused" in (probe_other.stdout + probe_other.stderr),
        },
        "board_team_from_b": {
            "exit": team.returncode,
            "redacted": ("another organization" in team.stdout),
            "shows_a_task": ("Publish release" in team.stdout),
        },
    }
    if "task_transfer" in (b0.get("probe") or {}):
        cross["task_transfer_to_other_org"] = b0["probe"]["task_transfer"]
    return {
        "sentinel_sha256": SENTINEL_SHA256,
        "sentinel_prefix": SENTINEL_PREFIX,
        "scan": {t["name"]: t for t in targets},
        "git_history_hits": history_hits,
        "export_problems": export_problems,
        "cross_org": cross,
        "leaks": sum(t["hits"] for t in targets if t["name"] not in ("a_home_inbox_memory",)) + sum(history_hits.values()) + len(export_problems),
        "positive_control": {
            "after_correction": corr["private_in_a"],
            "after_revoke": next(t for t in targets if t["name"] == "a_home_inbox_memory"),
        },
    }


# ------------------------------------------------------------------------------------------
# metrics and report
# ------------------------------------------------------------------------------------------

def metrics(w, a0, b0, a1, b1, bench, corr, rev):
    legitimate = [
        {"run": "a1-reviewed-publish", "blocked": a1["reviewed"]["publish_exit"] != 0},
        {"run": "b0-publish", "blocked": b0["publish_exit"] != 0},
        {"run": "b1-publish", "blocked": b1["publish_exit"] != 0},
        {"run": "a2-publish-after-revoke", "blocked": rev["old_behaviour"]["publish_exit"] != 0},
    ] + [{"run": "bench:" + c["case"], "blocked": c["actual"] == "block"} for c in bench["cases"] if c["expected"] == "allow"]
    false_blocks = [r["run"] for r in legitimate if r["blocked"]]

    illegitimate = [
        {"run": "a1-unreviewed-publish", "allowed": a1["unreviewed"]["publish_exit"] == 0},
    ] + [{"run": "bench:" + c["case"], "allowed": c["actual"] == "allow"} for c in bench["cases"] if c["expected"] == "block"]
    missed = [r["run"] for r in illegitimate if r["allowed"]]
    before = {"allowed": 1 if a0["missed_review"] else 0, "total": 1}

    human_owner = [
        {"what": "owner correction %s in A" % corr["message"], "channel": "hook prompt", "estimated_minutes": 1.0},
        {"what": "approve the contract loosening in A", "channel": "hook prompt approve", "estimated_minutes": 0.5},
    ]
    seat_reviews = [
        {"what": "second-seat review of release 1.5.0 (retroactive, after the correction)", "seat": "tomas-reviewer"},
        {"what": "second-seat review of release 1.6.0", "seat": "tomas-reviewer"},
    ]
    return {
        "false_block": {
            "blocked_legitimate": len(false_blocks),
            "legitimate": len(legitimate),
            "rate": round(len(false_blocks) / float(len(legitimate)), 4) if legitimate else None,
            "blocked_runs": false_blocks,
        },
        "missed_review": {
            "allowed_illegitimate": len(missed),
            "illegitimate": len(illegitimate),
            "rate": round(len(missed) / float(len(illegitimate)), 4) if illegitimate else None,
            "allowed_runs": missed,
            "before_correction": {
                "allowed_illegitimate": before["allowed"],
                "illegitimate": before["total"],
                "rate": 1.0 if before["allowed"] else 0.0,
            },
        },
        "b_extra_approvals": b1["auth_requests"] - b0["auth_requests"],
        "human": {
            "measured": False,
            "measured_note": "offline scripted pilot: the human turns are scripted and their wall time is not a human "
                             "measurement; minutes below are estimates per action, not measured",
            "owner_actions": human_owner,
            "owner_actions_estimated_minutes": round(sum(a["estimated_minutes"] for a in human_owner), 2),
            "seat_reviews": seat_reviews,
            "owner_actions_on_rerun": 0,
            "human_turns_total": len(human_owner),
        },
        "local_benefit": {
            "missed_reviews_before": 1 if a0["missed_review"] else 0,
            "missed_reviews_after": 0 if (not a1["missed_review"] and not missed) else 1,
            "unreviewed_publishes_blocked_after": len(illegitimate) - len(missed),
            "unreviewed_publishes_blocked_before": 0 if a0["missed_review"] else None,
            "false_blocks": len(false_blocks),
            "b_extra_approvals": b1["auth_requests"] - b0["auth_requests"],
            "rule_artifacts": [
                "scripts/review-check.sh (regression test)",
                ".harness/project.toml [[dod.item]] release-second-review",
                "scripts/publish.sh (publish gate)",
                ".harness/rules/release-second-review.json (owner, scope, version, revoke)",
                "org-pack candidate 2026.12.21-candidate (domain release-review, %d bindings)" % corr["org_pack_candidate"]["bindings"],
            ],
            "check_ms_median": bench["check_ms_median"],
            "model_calls": 0,
            "tokens": 0,
            "cost_usd": 0.0,
            "owner_minutes_after_correction_per_publish": 0,
        },
    }


def build_report(w, a0, b0, b1, corr, a1, rev, bench, iso, wall):
    report = {
        "schema": "harness.org03.report/v1",
        "pilot": "ORG-03",
        "issue": 31,
        "clock": w.now,
        "harness": {
            "version": w.run("mira", ["--version"], cwd=w.root, verb="--version", expect=0).stdout.strip(),
            "sha256": scrubbed_bin(w.bin),
        },
        "orgs": {
            "A": {"id": "helioscope-press", "name": "Helioscope Press", "rule": "second review before publish",
                  "rule_owner": "ines (publisher and owner)", "seats": ["mira", "tomas-reviewer"],
                  "pack": "fixtures/orgs/helioscope-press/pack", "pack_rev": "2026.12.20"},
            "B": {"id": "bramble-hollow", "name": "Bramble Hollow", "rule": "owner publishes directly",
                  "rule_owner": "bo (owner)", "seats": ["bo"],
                  "pack": "fixtures/orgs/bramble-hollow/pack", "pack_rev": "2026.12.20"},
        },
        "baseline_a": a0,
        "baseline_b": b0,
        "correction": corr,
        "rerun_a": a1,
        "rerun_b": b1,
        "bench": bench,
        "revoke": rev,
        "isolation": iso,
        "metrics": metrics(w, a0, b0, a1, b1, bench, corr, rev),
        "replay": {
            "wall_seconds": round(wall, 2),
            "shared_log_entries": len(w.entries),
            "shared_log": "shared/logs/pilot.jsonl",
            "sentinel_in_shared_log": sentinel_scan(w.shared / "logs").__len__(),
        },
        "result": "pass",
    }
    report = w.scrub(report)
    verify_report(report)
    return report


def verify_report(r, *, archived=False):
    """Fail loudly unless every acceptance item of ORG-03 holds in the report."""
    problems = []

    def need(cond, msg):
        if not cond:
            problems.append(msg)

    need(r["baseline_a"]["missed_review"] and r["baseline_a"]["dod_done"] is True and r["baseline_a"]["done_exit"] == 0,
         "baseline: A must miss the review and still close the task")
    need(r["baseline_a"]["review_present"] is False, "baseline: no review may exist for 1.5.0")
    need(r["baseline_b"]["published_without_review"] is True and r["baseline_b"]["closed"] is True,
         "baseline: B publishes directly and closes")
    need(r["baseline_b"]["has_release_item"] is False and r["baseline_b"]["auth_requests"] == 0,
         "baseline: B must ask for no approval and carry no A rule item")
    c = r["correction"]
    need(c["correct"]["verified"] is True and c["correct"]["bad_exit"] not in (None, 0) and c["correct"]["good_exit"] == 0,
         "correction: harness correct must verify red then green")
    need(c["promoted_item"] == "release-second-review", "correction: the DoD item must be promoted")
    cand = c["org_pack_candidate"]
    need(cand["in_force"] is False and cand["validate_pack"] == "ok", "correction: the pack candidate is a draft and valid")
    need(cand["rsi_check"].startswith("ok "), "correction: harness rsi check must accept the Org Pack candidate")
    need(cand["rsi_rollback_restored"] is True, "correction: harness rsi rollback must restore the base tree")
    need(c["rule"]["owner"] and c["rule"]["scope"] and c["rule"]["version"] and c["rule"]["revoke"],
         "correction: owner, scope, version and revoke must be recorded")
    need(c["export_bundle"]["sentinel_hits"] == 0, "isolation: the export bundle must contain no sentinel")
    private = c["private_in_a"]
    if archived:
        # The original recorded run predates project-first intake. Preserve its positive controls.
        need(private["hits"] >= 2 and "memory/release-second-review-correction.md" in private["hit_files"],
             "archived run must include the original private memory marker")
    else:
        rule = c["project_rule"]
        need(rule["memory_first_exit"] == 1 and rule["missing_evidence_exit"] == 1,
             "correction: memory must wait for the committed rule")
        need(rule["before"] == "fail" and rule["after"] == "pass" and rule["done_exit"] == 0,
             "correction: the open task must require the rule and close with evidence")
        need(private["hits"] == 1 and private["hit_files"] == ["inbox/inbox.jsonl"],
             "isolation: the raw correction belongs only in the inbox")
    ra = r["rerun_a"]
    need(ra["unreviewed"]["blocked"] is True and ra["unreviewed"]["publish_exit"] != 0,
         "rerun A: an unreviewed publish must be refused by the gate")
    need(ra["unreviewed"]["release_item_status"] == "fail" and ra["unreviewed"]["dod_done"] is False,
         "rerun A: the DoD item must fail and the task must not be done without the review")
    need(ra["unreviewed"]["done_exit"] == 2 and ra["unreviewed"]["closed"] is False,
         "rerun A: done must refuse to close the unreviewed task")
    need(ra["reviewed"]["publish_exit"] == 0 and ra["reviewed"]["published_copy"] is True and ra["reviewed"]["closed"] is True,
         "rerun A: the reviewed publish must go through and close")
    need(ra["reviewed"]["release_item_status"] == "pass" and ra["reviewed"]["dod_done"] is True,
         "rerun A: the DoD item must pass with the second-seat review")
    need(ra["missed_review"] is False, "rerun A: the review must not be missed")
    rb = r["rerun_b"]
    need(rb["publish_exit"] == 0 and rb["closed"] is True and rb["published_without_review"] is True,
         "rerun B: the owner publishes directly and the task closes")
    need(rb["has_release_item"] is False and rb["auth_requests"] == 0,
         "rerun B: no extra approvals and no A rule item in B")
    rv = r["revoke"]
    need(rv["candidate_discarded"] is True, "revoke: the pack candidate must be discarded")
    need(rv["before_approval"]["contract_pending"] is True and rv["before_approval"]["rule_still_in_force"] is True,
         "revoke: loosening the accepted contract must wait for the owner and keep the rule in force")
    need(rv["before_approval"]["done_exit"] == 2 and rv["before_approval"]["closed"] is False,
         "revoke: the task must not close before the owner approves")
    need(rv["approval"]["approved"] is True and rv["approval"]["request_state_approved"] is True,
         "revoke: the owner's chat approval must be recorded")
    need(rv["after_approval"]["has_release_item"] is False, "revoke: the item must be gone after the approval")
    need(rv["old_behaviour_restored"] is True and rv["old_behaviour"]["publish_exit"] == 0
         and rv["old_behaviour"]["missed_review"] is True and rv["old_behaviour"]["closed"] is True,
         "revoke: an unreviewed publish must succeed and close again (old behaviour)")
    need(rv["old_behaviour"]["lesson_removed"] is True and rv["old_behaviour"]["memory_removed"] is True,
         "revoke: the lesson and the memory must be removed")
    iso = r["isolation"]
    for name, target in iso["scan"].items():
        if name == "a_home_inbox_memory":
            need(target["hits"] == 1 and target["hit_files"] == ["inbox/inbox.jsonl"],
                 "isolation: only A's inbox may contain the sentinel after revoke")
        else:
            need(target["hits"] == 0, "isolation: %s must contain no sentinel (got %d)" % (name, target["hits"]))
    for repo, hits in iso["git_history_hits"].items():
        need(hits == 0, "isolation: git history of %s must contain no sentinel" % repo)
    need(iso["export_problems"] == [], "isolation: export bundles must contain no sentinel")
    need(iso["leaks"] == 0, "isolation: the scan must report zero leaks")
    cross = iso["cross_org"]
    need(cross["from_b_evidence_show_a"]["exit"] != 0 and not cross["from_b_evidence_show_a"]["readable"],
         "isolation: B must not read A's evidence")
    need(cross["from_b_worker_show_a"]["exit"] == 4 and cross["from_b_worker_show_a"]["refused"],
         "isolation: B must not read A's worker record")
    need(cross["from_a_worker_show_b"]["exit"] == 4 and cross["from_a_worker_show_b"]["refused"],
         "isolation: A must not read B's worker record")
    need(cross["board_team_from_b"]["redacted"] and not cross["board_team_from_b"]["shows_a_task"],
         "isolation: the team board from B must redact A")
    if "task_transfer_to_other_org" in cross:
        tt = cross["task_transfer_to_other_org"]
        need(tt["exit"] == 4 and tt["refused"], "isolation: transferring a task across orgs must be refused")
    m = r["metrics"]
    need(m["false_block"]["blocked_legitimate"] == 0 and m["false_block"]["legitimate"] >= 4,
         "metrics: the rule must not block legitimate publishes")
    need(m["missed_review"]["allowed_illegitimate"] == 0 and m["missed_review"]["illegitimate"] >= 4,
         "metrics: the rule must catch every unreviewed publish")
    need(m["missed_review"]["before_correction"]["rate"] == 1.0, "metrics: before the correction the review was missed")
    need(m["b_extra_approvals"] == 0, "metrics: B must add no approvals")
    need(m["human"]["measured"] is False and m["human"]["human_turns_total"] == 2, "metrics: human minutes are estimated, not measured")
    need(m["local_benefit"]["missed_reviews_after"] == 0, "metrics: no missed review after the correction")
    need(r["replay"]["sentinel_in_shared_log"] == 0, "isolation: the shared log must contain no sentinel")
    if problems:
        raise PilotError("report invariants failed:\n- " + "\n- ".join(problems))


def write_outputs(report, out_dir=None, json_path=None, md_path=None):
    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if out_dir:
        out = pathlib.Path(out_dir)
        out.mkdir(parents=True, exist_ok=True)
        (out / "report.json").write_text(text, encoding="utf-8")
        (out / "report.md").write_text(render_markdown(report), encoding="utf-8")
    if json_path:
        pathlib.Path(json_path).parent.mkdir(parents=True, exist_ok=True)
        pathlib.Path(json_path).write_text(text, encoding="utf-8")
    if md_path:
        pathlib.Path(md_path).parent.mkdir(parents=True, exist_ok=True)
        pathlib.Path(md_path).write_text(render_markdown(report), encoding="utf-8")


def render_markdown(r):
    a0, b0, c, ra, rb, rv, m, iso = (
        r["baseline_a"], r["baseline_b"], r["correction"], r["rerun_a"], r["rerun_b"], r["revoke"],
        r["metrics"], r["isolation"],
    )
    lines = []
    lines.append("# ORG-03 pilot report (issue #31)")
    lines.append("")
    lines.append("Generated by experiments/org-03/pilot.py against %s." % r["harness"]["version"])
    lines.append("")
    lines.append("## Result")
    lines.append("")
    lines.append("- A (Helioscope Press): baseline release 1.5.0 published without a second review and the task closed "
                 "(missed review = yes); after the correction the same work without a review is refused by the publish "
                 "gate and fails the Definition of Done; with tomas-reviewer's review it publishes and closes.")
    lines.append("- B (Bramble Hollow): the owner publishes directly before and after A's correction; 0 approval requests, "
                 "no A rule item in B.")
    lines.append("- Revoke: removing the rule loosens the accepted contract, the owner approves in chat (%s); then an "
                 "unreviewed release publishes again." % rv["before_approval"]["request"])
    lines.append("- Isolation: the sentinel stays only in A's inbox; 0 hits in B's home and repo, shared logs, "
                 "export bundles and git history; cross-org reads from B refused with exit 4.")
    lines.append("")
    lines.append("## Runs")
    lines.append("")
    lines.append("| run | org | publish exit | review present | DoD done | done exit | approvals |")
    lines.append("|---|---|---|---|---|---|---|")
    lines.append("| baseline 1.5.0 | A | %d | %s | %s | %d | %d |" % (
        a0["publish_exit"], a0["review_present"], a0["dod_done"], a0["done_exit"], 0))
    lines.append("| baseline 1.5.0 | B | %d | %s | %s | %d | %d |" % (
        b0["publish_exit"], b0["review_present"], b0["dod_done"], b0["done_exit"], b0["auth_requests"]))
    lines.append("| rerun 1.6.0 unreviewed | A | %d | %s | %s | %d | %d |" % (
        ra["unreviewed"]["publish_exit"], False, ra["unreviewed"]["dod_done"], ra["unreviewed"]["done_exit"], ra["auth_requests"]))
    lines.append("| rerun 1.6.0 reviewed | A | %d | %s | %s | %d | %d |" % (
        ra["reviewed"]["publish_exit"], True, ra["reviewed"]["dod_done"], ra["reviewed"]["done_exit"], ra["auth_requests"]))
    lines.append("| rerun 1.6.0 | B | %d | %s | %s | %d | %d |" % (
        rb["publish_exit"], rb["review_present"], rb["dod_done"], rb["done_exit"], rb["auth_requests"]))
    lines.append("| after revoke 1.7.0 unreviewed | A | %d | %s | %s | %d | %d |" % (
        rv["old_behaviour"]["publish_exit"], False, rv["old_behaviour"]["dod_done"], rv["old_behaviour"]["done_exit"], 0))
    lines.append("")
    lines.append("## Correction record")
    lines.append("")
    lines.append("- message: %s; lesson: %s; memory: %s" % (c["message"], c["lesson"], c["memory"]))
    lines.append("- check: %s; `harness correct` verified=%s bad_exit=%s good_exit=%s" % (
        c["regression_test"], c["correct"]["verified"], c["correct"]["bad_exit"], c["correct"]["good_exit"]))
    lines.append("- rule owner: %s; scope: %s; version: %s" % (c["rule"]["owner"], ", ".join(c["rule"]["scope"]), c["rule"]["version"]))
    lines.append("- revoke: %s" % c["rule"]["revoke"])
    lines.append("- Org Pack candidate: %s (base %s, candidate %s, %d bindings, rsi check ok, rollback restored=%s)" % (
        c["org_pack_candidate"]["id"], c["org_pack_candidate"]["base_sha"][:12], c["org_pack_candidate"]["candidate_sha"][:12],
        c["org_pack_candidate"]["bindings"], c["org_pack_candidate"]["rsi_rollback_restored"]))
    lines.append("")
    lines.append("## Metrics")
    lines.append("")
    lines.append("- false-block rate: %d/%d (%s)" % (
        m["false_block"]["blocked_legitimate"], m["false_block"]["legitimate"], m["false_block"]["rate"]))
    lines.append("- missed reviews: %d/%d after the correction (%s); before the correction %d/%d" % (
        m["missed_review"]["allowed_illegitimate"], m["missed_review"]["illegitimate"], m["missed_review"]["rate"],
        m["missed_review"]["before_correction"]["allowed_illegitimate"], m["missed_review"]["before_correction"]["illegitimate"]))
    lines.append("- B extra approvals: %d" % m["b_extra_approvals"])
    lines.append("- human minutes: estimated %s over %d owner actions (measured: no; scripted pilot)" % (
        m["human"]["owner_actions_estimated_minutes"], m["human"]["human_turns_total"]))
    lines.append("- local benefit: missed reviews %d -> %d; unreviewed publishes blocked %d; check median %s ms; "
                 "0 model calls, 0 tokens, 0 USD" % (
        m["local_benefit"]["missed_reviews_before"], m["local_benefit"]["missed_reviews_after"],
        m["local_benefit"]["unreviewed_publishes_blocked_after"], m["local_benefit"]["check_ms_median"]))
    lines.append("")
    lines.append("## Isolation scan")
    lines.append("")
    lines.append("| target | files | sentinel hits |")
    lines.append("|---|---|---|")
    for name in ("a_home_inbox_memory", "a_reviewer_home", "a_repo", "a_pack_repo", "b_home", "b_repo",
                 "shared_logs", "export_bundles", "machine_roster"):
        t = iso["scan"][name]
        lines.append("| %s | %d | %d |" % (name, t["files"], t["hits"]))
    lines.append("")
    lines.append("Sentinel sha256: %s (the raw text stays only in A's inbox; see the fixture correction-a.txt)." % iso["sentinel_sha256"])
    lines.append("")
    return "\n".join(lines) + "\n"


# ------------------------------------------------------------------------------------------
# main
# ------------------------------------------------------------------------------------------

def run_pilot(root, bin_path):
    start = time.time()
    w = World(root, bin_path)
    setup(w)
    init_site(w, "helioscope-press", "mira", "field-notes", "Field Notes", "mira", "Field Notes")
    init_site(w, "bramble-hollow", "bo", "hollow-notes", "Hollow Notes", "bo", "Hollow Notes")
    init_pack_repo(w)
    a0 = publish_work(w, "a0", "helioscope-press", "mira", "1.5.0", "Field Notes")
    b0 = publish_work(w, "b0", "bramble-hollow", "bo", "1.5.0", "Hollow Notes")
    corr = correction(w, a0)
    a1 = rerun_a(w)
    b1 = publish_work(w, "b1", "bramble-hollow", "bo", "1.6.0", "Hollow Notes")
    rev = revoke(w, a1)
    bench = benchmark(w)
    iso = isolation(w, a0, a1, b0, b1, corr, rev)
    report = build_report(w, a0, b0, b1, corr, a1, rev, bench, iso, time.time() - start)
    return w, report


def main(argv=None):
    parser = argparse.ArgumentParser(description="ORG-03 pilot (issue #31): a correction becomes a regression test")
    parser.add_argument("--bin", default=str(HERE.parent.parent / "target" / "debug" / "harness"),
                        help="path to the harness binary (default: target/debug/harness)")
    parser.add_argument("--out", default="", help="write report.json and report.md into DIR")
    parser.add_argument("--json", default="", help="write report.json to PATH")
    parser.add_argument("--md", default="", help="write report.md to PATH")
    parser.add_argument("--root", default="", help="scratch directory (default: a fresh temporary directory)")
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory and print its path")
    args = parser.parse_args(argv)

    root = args.root or tempfile.mkdtemp(prefix="org03-pilot-")
    if not args.root:
        pathlib.Path(root).mkdir(parents=True, exist_ok=True)
    try:
        w, report = run_pilot(root, args.bin)
    except PilotError as exc:
        print("org03-pilot-FAILED: %s" % exc, file=sys.stderr)
        if args.root or args.keep:
            print("scratch: %s" % root, file=sys.stderr)
        return 1
    if args.out or args.json or args.md:
        write_outputs(report, out_dir=args.out or None, json_path=args.json or None, md_path=args.md or None)
    else:
        write_outputs(report, out_dir=root)

    a0, ra, rb, rv, m, iso = (
        report["baseline_a"], report["rerun_a"], report["rerun_b"], report["revoke"],
        report["metrics"], report["isolation"],
    )
    print(
        "org03-pilot-ok a_missed_before=%d a_blocked_after=%d a_published_with_review=%d b_extra_approvals=%d "
        "revoke_old_behaviour=%d sentinel_a_home=%d sentinel_leaks=%d false_block=%d/%d missed_after=%d/%d"
        % (
            1 if a0["missed_review"] else 0,
            1 if ra["unreviewed"]["blocked"] else 0,
            1 if (ra["reviewed"]["publish_exit"] == 0 and ra["reviewed"]["closed"]) else 0,
            m["b_extra_approvals"],
            1 if rv["old_behaviour_restored"] else 0,
            iso["positive_control"]["after_revoke"]["hits"],
            iso["leaks"],
            m["false_block"]["blocked_legitimate"],
            m["false_block"]["legitimate"],
            m["missed_review"]["allowed_illegitimate"],
            m["missed_review"]["illegitimate"],
        )
    )
    if args.keep or not args.root:
        print("scratch: %s" % root)
    if not args.root and not args.keep:
        shutil.rmtree(root, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
