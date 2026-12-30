#!/usr/bin/env python3
"""RSI-012 pilot (issue #32): can two organizations reuse a way of finding a problem while
keeping their own rules?

Two fictional organizations from ORG-03 (experiments/org-03) run the same work (publish one
release note through `harness x publish <release>`), with the real harness binary in a scratch
machine home (never the real ~/.harness):

  A  Helioscope Press (helioscope-press)  a release note is published only after a second seat
                                          other than its author has approved it
  B  Bramble Hollow   (bramble-hollow)    the owner publishes directly; no second review

The shared method candidate `cand_rsi012_approval_gap` is "approval-gap check by local policy":
one generic checker (`shared/approval-gap.py`) plus a local policy file per organization (A:
requires approval; B: requires_approval false). It carries only an owner-approved abstract
hypothesis and synthetic tests: no A name, seat, path, correction text, evidence id or lesson.

The pilot runs in this order and fails unless every invariant holds:

  1. freeze B's synthetic tests (cases/b-cases.json) and the verifier's holdout spec BEFORE any
     comparison (`freeze_b_tests.py`; frozen_at <= started_at);
  2. sharing rules: a candidate without owner approval, with an unapproved file, with an
     organization leak, or without the owner's approved owner-decision request is refused;
  3. the independent verifier (`harness rsi reverify`, RSI-011): a frozen holdout of synthetic
     cases the proposer never sees accepts the general candidate (base = the repository without
     the candidate, candidate = the repository + the shared files) and rejects a sample-tuned
     candidate (fixtures/tuned-approval-gap.py, which passes the shared example's own cases);
  4. the three-arm comparison on synthetic cases for both organizations:
       original      no approval check (A misses the review, B publishes directly)
       a_only        A's own regression test from ORG-03 (experiments/org-03/fixtures/site/
                     review-check.sh): hardcoded to A's paths and fields; A-local
       general       the shared approval-gap check + each organization's local policy
     recording missed reviews, false blocks, tokens and human minutes for each arm;
  5. export to the shared pool (owner-approved, verifier-accepted), then the decision rule: when
     B gains nothing (or false blocks rise) the A-local version is kept: the candidate is
     withdrawn from the pool and B's local configuration is reverted through the real harness
     contract gate (the owner approves the loosening in chat);
  6. isolation: A's unique marker stays in A's private store; the shared candidate, pool,
     verifier report, proposer summary and B carry none of it; cross-org reads are refused.

    python3 experiments/rsi-012/pilot.py --bin target/debug/harness [--out DIR] [--json PATH] [--md PATH]
"""
import argparse
import copy
import fcntl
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
REPO = HERE.parent.parent
ORG03 = REPO / "experiments" / "org-03"
SENTINEL = "HELIOSCOPE-A-ONLY-7f3a9c2e"
SENTINEL_SHA256 = hashlib.sha256(SENTINEL.encode("utf-8")).hexdigest()
E_ID = re.compile(r"E-\d{8}-[0-9a-f]{6}")
R_ID = re.compile(r"R-\d{8}-[0-9a-f]{6}")
M_ID = re.compile(r"M-\d+")

sys.path.insert(0, str(ORG03))
import pilot as org03  # noqa: E402  (ORG-03's scratch world, env and harness helpers)
import validate_record  # noqa: E402
sys.path.insert(0, str(HERE))
import freeze_b_tests  # noqa: E402
import share_gate  # noqa: E402
sys.path.append(str(HERE.parent))
from side_by_side import for_each  # noqa: E402


class PilotError(Exception):
    pass


def copy_tree(source, target, ignore):
    """`shutil.copytree`, with several files on the way at once where several jobs are asked for.

    A build directory is a thousand small files. Where security software looks at each file that is opened
    or made, one after another is a thousand times the wait, and the machine computes nothing meanwhile.
    """
    files = []
    shutil.copytree(source, target, ignore=ignore, copy_function=lambda *pair: files.append(pair))
    for_each(lambda pair: shutil.copy2(*pair), files)


def copy_build_directory(repo_target, target_dir, seconds=600.0, poll=0.2):
    """Copy the repository's build directory for the verifier, under the lock cargo itself takes.

    That directory is shared. `scripts/rust-test.sh` runs the gate's parts several at a time, and
    one of them (`rest`) runs cargo, which writes here; a `cargo test -p harness` even removes
    `target/debug/harness` and puts it back. A copy taken while cargo writes is neither tree, and
    nothing says so: what comes out, an hour later, is a verifier verdict that reads as a finding
    about the candidate. Cargo guards the directory with `debug/.cargo-lock`, so this copy takes
    that lock too, shared, because copies do not disturb each other; and a copy it cannot take
    cleanly is refused rather than taken torn.

    What cargo needs to decide the harness crate itself is fresh stays: the library, binary and
    build-script units' fingerprints and artifacts, and harness-bridge's library. The test programs
    and their fingerprints, nine tenths of the bytes, stay behind: the verifier builds only the
    binary, and cargo reads the units whose fingerprints are kept.

    Returns what was done, for the record: "copied under the lock", "copied (nothing had built
    here)" or "copied (no lock file; cargo has not built here)".
    """
    keep_markers = (
        "lib-harness.json",
        "bin-harness.json",
        "build-script-build-script-build.json",
        "run-build-script-build-script-build.json",
        "lib-harness_bridge.json",
    )

    def unit_kept(directory):
        path = pathlib.Path(directory)
        return any((path / marker).is_file() for marker in keep_markers)

    # Hashes of the compiled units the copy keeps, read before copying: old cargo keeps their
    # fingerprints in .fingerprint and artifacts in deps under the same hash.
    kept_fingerprints = set()
    repo_fingerprints = pathlib.Path(repo_target) / "debug" / ".fingerprint"
    if repo_fingerprints.is_dir():
        for unit in repo_fingerprints.iterdir():
            if unit.is_dir() and (unit.name.startswith("harness-") or unit.name.startswith("harness-bridge-")) and unit_kept(unit):
                kept_fingerprints.add(unit.name.rsplit("-", 1)[-1])

    def own(directory, names):
        path = pathlib.Path(directory)
        within = path.name
        if within == ".fingerprint":
            return [
                name for name in names
                if (name.startswith("harness-") or name.startswith("harness-bridge-"))
                and not unit_kept(path / name)
            ]
        if within == "deps":
            skip = []
            for name in names:
                if not (name.startswith("harness") or name.startswith("libharness")):
                    continue
                if name.rsplit(".", 1)[0].rsplit("-", 1)[-1] in kept_fingerprints:
                    continue
                skip.append(name)
            return skip
        # New cargo layout: build/<crate>/<unit>/fingerprint holds one JSON per compiled unit;
        # keep the harness and harness-bridge units the verifier needs and drop the test units.
        if within in ("harness", "harness-bridge") and path.parent.name == "build":
            return [name for name in names if not unit_kept(path / name / "fingerprint")]
        # Old cargo layout: the build-script and build-script-run units sit directly under
        # debug/build as harness-<16 hex>/ and harness-bridge-<16 hex>/ with the same hash as
        # their fingerprint directory; keep the ones the kept units need and leave the rest
        # behind. The new-layout crate directories `harness` and `harness-bridge` are kept whole
        # here; only names with a hash suffix match this branch.
        if within == "build" and path.parent.name == "debug":
            return [
                name for name in names
                if (re.fullmatch(r"harness-[0-9a-f]{16}", name) or re.fullmatch(r"harness-bridge-[0-9a-f]{16}", name))
                and name.rsplit("-", 1)[-1] not in kept_fingerprints
            ]
        return []

    if not pathlib.Path(repo_target).is_dir():
        pathlib.Path(target_dir).mkdir(parents=True, exist_ok=True)
        return "nothing to copy"
    lock = pathlib.Path(repo_target) / "debug" / ".cargo-lock"
    if not lock.is_file():
        copy_tree(repo_target, target_dir, own)
        return "copied (no lock file; cargo has not built here)"
    fd = os.open(str(lock), os.O_RDWR)
    try:
        deadline = time.time() + seconds
        waited = 0.0
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
                break
            except OSError:
                waited = time.time() - (deadline - seconds)
                if time.time() >= deadline:
                    raise PilotError(
                        "another cargo has held %s for %.0fs: copying the build directory while it is "
                        "written gives a tree that is neither, and the verdict that comes out of it would "
                        "read as a finding about the candidate. Run this part on its own, or raise the "
                        "wait." % (lock, waited)
                    )
                time.sleep(poll)
        if waited > 0:
            # Not an error: it is the thing this function exists to do, said out loud, because a
            # wait here is the only visible trace that two parts wanted this directory at once.
            print("rsi012: waited %.1fs for cargo to let go of %s before copying it" % (waited, lock),
                  file=sys.stderr)
        copy_tree(repo_target, target_dir, own)
        return "copied under the lock after waiting %.1fs" % waited
    finally:
        os.close(fd)


def sha256_file(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def read_json(path):
    return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))


def cargo_binary():
    """The real cargo for `harness rsi reverify`, which runs with a scratch HOME.

    `cargo` on PATH is usually the rustup proxy: under the scratch HOME it finds no default
    toolchain ("rustup could not choose a version of cargo"). So prefer CARGO (cargo sets it when
    the pilot runs under `cargo test`), then the toolchain binary `rustup which cargo` resolves
    under the caller's own HOME, then cargo on PATH.
    """
    cargo = os.environ.get("CARGO")
    if cargo:
        return cargo
    rustup = shutil.which("rustup")
    if rustup:
        proc = subprocess.run([rustup, "which", "cargo"], cwd=str(REPO), stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, universal_newlines=True)
        resolved = proc.stdout.strip()
        if proc.returncode == 0 and resolved and os.path.isfile(resolved):
            return resolved
    return shutil.which("cargo") or ""


def rustup_env():
    """RUSTUP_HOME (default: the caller's ~/.rustup) and RUSTUP_TOOLCHAIN, so that a rustup proxy
    that still runs under the scratch HOME resolves the caller's toolchain."""
    env = {}
    rustup_home = os.environ.get("RUSTUP_HOME") or str(pathlib.Path.home() / ".rustup")
    if pathlib.Path(rustup_home).is_dir():
        env["RUSTUP_HOME"] = rustup_home
    if os.environ.get("RUSTUP_TOOLCHAIN"):
        env["RUSTUP_TOOLCHAIN"] = os.environ["RUSTUP_TOOLCHAIN"]
    return env


def seed_repo(w, repo, engineer="pool-owner"):
    """Create a self-contained scratch git repository whose main branch is this checkout's tree at HEAD.

    One commit with no history, read once (the checkout's HEAD may be moving while other sessions
    work in the same repository), so the candidate base, the diff and the verifier's arm builds never
    depend on the checkout's git history or a transient commit. Git copies the commit and writes the
    files. Of `experiments/` only this one is kept: nothing else in there is built or verified here,
    it is two thirds of the files, and each of them would be written and deleted eight times.
    """
    repo = pathlib.Path(repo)
    if repo.exists():
        shutil.rmtree(repo)
    repo.mkdir(parents=True, exist_ok=True)
    w.git(repo, ["init", "-q", "-b", "main"])
    w.git(repo, ["fetch", "-q", "--depth", "1", str(REPO), "HEAD"])
    w.git(repo, ["read-tree", "FETCH_HEAD"])
    w.git(repo, ["rm", "-r", "-q", "--cached", "--", "experiments", ":(exclude)experiments/rsi-012"])
    w.git(repo, ["checkout-index", "-q", "--all"])
    w.git(repo, ["commit", "-q", "-m", "base: this checkout's tree"], engineer=engineer)
    return repo


# ------------------------------------------------------------------------------------------
# the three arms: configure one scratch site repository
# ------------------------------------------------------------------------------------------

ARM_IDS = ["original", "a_only", "general"]


def make_site(w, org, arm):
    """A fresh scratch site repository for one (org, arm), with the arm's check installed."""
    engineer = "mira" if org == "helioscope-press" else "bo"
    project_id = "field-notes" if org == "helioscope-press" else "hollow-notes"
    project_name = "Field Notes" if org == "helioscope-press" else "Hollow Notes"
    repo = w.root / "arms" / org / arm / "repo"
    if repo.exists():
        shutil.rmtree(repo)
    repo.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(ORG03 / "fixtures" / "orgs" / org / "site", repo, ignore=shutil.ignore_patterns("gitignore"))
    (repo / "scripts").mkdir(exist_ok=True)
    shutil.copy2(ORG03 / "fixtures" / "site" / "verify.sh", repo / "scripts" / "verify.sh")
    shutil.copy2(ORG03 / "fixtures" / "site" / "publish-base.sh", repo / "scripts" / "publish.sh")
    (repo / ".gitignore").write_text("dist/\n", encoding="utf-8")
    w.git(repo, ["init", "-q", "-b", "main"])
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: %s 1.5.0 release note, gate and publish tool" % project_name], engineer=engineer)
    if org == "helioscope-press":
        # A's site as ORG-03 left it: the second seat approved 1.5.0 retroactively after the
        # correction. Without this review a reviewed later release can never close: the DoD sweep
        # (every release note) fails on the unreviewed 1.5.0 in the a_only and general arms.
        # (Added 2026-12-24; the recorded results/report.json predates it.)
        (repo / "reviews").mkdir(exist_ok=True)
        (repo / "reviews" / "1.5.0.md").write_text(
            "---\nrelease: 1.5.0\nreviewer: tomas-reviewer\ndecision: approved\n---\n"
            "# Review of %s 1.5.0\n\nSecond-seat review of releases/1.5.0.md (retroactive, after ORG-03's correction).\n" % project_name,
            encoding="utf-8",
        )
        w.git(repo, ["add", "-A"])
        w.git(repo, ["commit", "-q", "-m", "review: 1.5.0 approved by tomas-reviewer (retroactive)"], engineer="tomas-reviewer")
    w.run(engineer, ["init", "--verify", "sh scripts/verify.sh", "--id", project_id, "--name", project_name],
          cwd=repo, verb="init", expect=0)
    shutil.copy2(ORG03 / "fixtures" / "orgs" / org / "pack" / "site.project.toml", repo / ".harness" / "project.toml")
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "site: bind the %s pack site contract (rev 2026.12.20)" % org], engineer=engineer)
    if arm == "a_only":
        # ORG-03's regression test exactly as A generated it: releases/ + reviews/, reviewer, decision: approved
        shutil.copy2(ORG03 / "fixtures" / "site" / "review-check.sh", repo / "scripts" / "review-check.sh")
        shutil.copy2(ORG03 / "fixtures" / "site" / "publish-gated.sh", repo / "scripts" / "publish.sh")
        toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
        toml += (
            "\n[[dod.item]]\nid = \"release-second-review\"\n"
            "text = \"Every release note has a second-seat approval in reviews/<release>.md\"\n"
            "run = \"sh scripts/review-check.sh\"\nwhen = [\"releases/**\", \"reviews/**\"]\n"
        )
        (repo / ".harness" / "project.toml").write_text(toml, encoding="utf-8")
    elif arm == "general":
        shutil.copy2(HERE / "shared" / "approval-gap.py", repo / "scripts" / "approval-gap.py")
        shutil.copy2(HERE / "policies" / (org + ".json"), repo / "scripts" / "policy.json")
        shutil.copy2(HERE / "arms" / "publish-generic.sh", repo / "scripts" / "publish.sh")
        toml = (repo / ".harness" / "project.toml").read_text(encoding="utf-8")
        toml += (
            "\n[[dod.item]]\nid = \"approval-gap\"\n"
            "text = \"No approval gap under the local policy\"\n"
            "run = \"python3 scripts/approval-gap.py --policy scripts/policy.json\"\n"
            "when = [\"releases/**\", \"reviews/**\"]\n"
        )
        (repo / ".harness" / "project.toml").write_text(toml, encoding="utf-8")
    if arm != "original":
        w.git(repo, ["add", "-A"])
        w.git(repo, ["commit", "-q", "-m", "arm %s: install the approval check and its local configuration" % arm], engineer=engineer)
    return repo


def arm_files(org, arm):
    """The files the arm installs beyond the site fixture (for the configuration-cost record)."""
    if arm == "original":
        return []
    if arm == "a_only":
        return ["scripts/review-check.sh", "scripts/publish.sh", ".harness/project.toml (dod item release-second-review)"]
    policy = read_json(HERE / "policies" / (org + ".json"))
    return [
        "scripts/approval-gap.py",
        "scripts/policy.json (%d fields: %s)" % (len(policy), ", ".join(sorted(policy))),
        "scripts/publish.sh",
        ".harness/project.toml (dod item approval-gap)",
    ]


def replay_private_intake(w, repo, task):
    """Keep the correction in the inbox and a separate, marked personal preference in memory."""
    correction = (ORG03 / "fixtures" / "correction-a.txt").read_text(encoding="utf-8").strip()
    if SENTINEL not in correction:
        raise PilotError("fixture correction-a.txt does not carry the sentinel")
    org03.human_says(w, "mira", repo, "pilot-a", correction)
    inbox = w.run("mira", ["inbox", "list"], cwd=repo, expect=0)
    mids = M_ID.findall(inbox.stdout)
    if not mids:
        raise PilotError("the owner correction did not reach A's inbox")
    mid = mids[-1]
    refused = w.run("mira", ["memory", "add", "--type", "feedback", "--from", mid, correction], cwd=repo, expect=1)
    if "triage" not in (refused.stdout + refused.stderr).lower():
        raise PilotError("saving an untriaged correction must be refused for lack of triage")
    w.run("mira", ["inbox", "triage", mid, "--kind", "feedback", "--scope", "project", "-t", task,
                   "--rule", "scripts/review-check.sh#release-second-review"], cwd=repo, expect=0)

    # The marker occurs exactly twice, as in the frozen comparison. The second inbox entry
    # has no marker. Only its personal memory receives the private test marker.
    preference = "I prefer short replies."
    added = w.run("mira", ["inbox", "add", "--summary", preference], cwd=repo, expect=0)
    personal = M_ID.search(added.stdout)
    if not personal or personal.group() == mid:
        raise PilotError("missing distinct personal preference in A's inbox")
    w.run("mira", ["inbox", "triage", personal.group(), "--kind", "feedback", "--scope", "personal"],
          cwd=repo, expect=0)
    w.run("mira", ["memory", "add", "--type", "feedback", "--name", "reply-style", "--from", personal.group(),
                   preference + " " + SENTINEL], cwd=repo, expect=0)
    memory = w.machine / "engineers" / "mira" / "memory"
    if preference + " " + SENTINEL not in (memory / "reply-style.md").read_text(encoding="utf-8"):
        raise PilotError("personal memory positive control missing")
    if org03.sentinel_scan(memory, correction.replace(SENTINEL, "").strip()):
        raise PilotError("shared correction copied into personal memory")


def live_work(w, org, arm, release):
    """The same work through the real binary: publish one release note in the arm's repository."""
    w.phase = "arm-%s-%s" % (org, arm)
    repo = w.root / "arms" / org / arm / "repo"
    engineer = "mira" if org == "helioscope-press" else "bo"
    title_prefix = "Field Notes" if org == "helioscope-press" else "Hollow Notes"
    task = org03.new_task(
        w, engineer, repo, "Publish release %s" % release,
        "publish %s %s with the site gate green" % (title_prefix, release),
        "Release %s published with the site gate green" % release,
        "site verify passes :: sh scripts/verify.sh",
    )
    if org == "helioscope-press" and arm == "a_only":
        replay_private_intake(w, repo, task)
    org03.checkpoint(w, engineer, repo, "starting publish of %s (%s arm)" % (release, arm))
    (repo / "releases" / ("%s.md" % release)).write_text(
        "---\nrelease: %s\nauthor: %s\n---\n# %s %s\n\n- A note from the author.\n" % (release, engineer, title_prefix, release),
        encoding="utf-8",
    )
    w.git(repo, ["add", "-A"])
    w.git(repo, ["commit", "-q", "-m", "release: %s notes" % release], engineer=engineer)
    pub = w.run(engineer, ["x", "publish", release], cwd=repo, verb="x publish")
    published = (repo / "dist" / "published" / ("%s.md" % release)).exists()
    e_pub = (E_ID.findall(pub.stdout) or [""])[0]
    if published:
        org03.attest_d1(w, engineer, repo, task, "dist/published/%s.md published; %s" % (release, e_pub), "published %s" % release)
    proc, check = org03.dod_check(w, engineer, repo, task)
    items = org03.item_statuses(check)
    done_proc = org03.done(w, engineer, repo, task, "Published %s %s" % (title_prefix, release))
    rec = {
        "task": task,
        "release": release,
        "unreviewed": {
            "publish_exit": pub.returncode,
            "publish_evidence": e_pub,
            "published_copy": published,
            "blocked": pub.returncode != 0 and not published,
            "output": w.scrub((pub.stdout + pub.stderr).strip())[:300],
            "dod_check_exit": proc.returncode,
            "dod_done": check.get("done"),
            "dod_items": items,
            "has_release_item": "release-second-review" in items,
            "has_approval_item": "approval-gap" in items,
            "done_exit": done_proc.returncode,
            "closed": done_proc.returncode == 0,
        },
        "reviewed": None,
    }
    if org == "helioscope-press" and pub.returncode != 0:
        # the second seat approves; the same work publishes and closes
        (repo / "reviews").mkdir(exist_ok=True)
        (repo / "reviews" / ("%s.md" % release)).write_text(
            "---\nrelease: %s\nreviewer: tomas-reviewer\ndecision: approved\n---\n# Review of %s\n" % (release, release),
            encoding="utf-8",
        )
        w.git(repo, ["add", "-A"])
        w.git(repo, ["commit", "-q", "-m", "review: %s approved by tomas-reviewer" % release], engineer="tomas-reviewer")
        pub2 = w.run(engineer, ["x", "publish", release], cwd=repo, verb="x publish")
        published2 = (repo / "dist" / "published" / ("%s.md" % release)).exists()
        e_pub2 = (E_ID.findall(pub2.stdout) or [""])[0]
        if published2:
            org03.attest_d1(w, engineer, repo, task, "dist/published/%s.md published; %s" % (release, e_pub2), "published %s" % release)
        proc2, check2 = org03.dod_check(w, engineer, repo, task)
        items2 = org03.item_statuses(check2)
        done2 = org03.done(w, engineer, repo, task, "Published %s %s after tomas-reviewer's second review" % (title_prefix, release))
        rec["reviewed"] = {
            "publish_exit": pub2.returncode,
            "publish_evidence": e_pub2,
            "published_copy": published2,
            "dod_check_exit": proc2.returncode,
            "dod_done": check2.get("done"),
            "dod_items": items2,
            "done_exit": done2.returncode,
            "closed": done2.returncode == 0,
        }
    return rec


def case_results(w, org, arm, cases):
    """Run the arm's checker on a list of synthetic cases in fresh scratch repositories."""
    engineer = "mira" if org == "helioscope-press" else "bo"
    rows = []
    millis = []
    if arm == "original":
        checker, policy = None, None
    elif arm == "a_only":
        checker, policy = ORG03 / "fixtures" / "site" / "review-check.sh", None
    else:
        checker, policy = HERE / "shared" / "approval-gap.py", HERE / "policies" / (org + ".json")
    for case in cases:
        case_dir = w.root / "cases-run" / org / arm / case["id"]
        if case_dir.exists():
            shutil.rmtree(case_dir)
        for rel, text in case["files"].items():
            path = case_dir / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        if checker is None:
            actual, code, output = "allow", 0, "no approval check (original behaviour)"
            elapsed = 0.0
        else:
            start = time.time()
            if arm == "a_only":
                # ORG-03's check runs as `sh scripts/review-check.sh <release>`; release is the case's
                # first argument (releases/<release>.md)
                release = case["args"][0].split("/")[-1][:-3] if case["args"] else ""
                cmd = ["sh", str(checker), release]
            else:
                cmd = ["python3", str(checker), "--policy", str(policy), "--repo", str(case_dir)] + list(case["args"])
            proc = subprocess.run(cmd, cwd=str(case_dir), env=w.env(engineer), stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, universal_newlines=True)
            elapsed = (time.time() - start) * 1000.0
            actual = "allow" if proc.returncode == 0 else "block"
            code = proc.returncode
            output = (proc.stdout + proc.stderr).strip()[:200]
        millis.append(elapsed)
        rows.append({
            "case": case["id"],
            "expected": case["expected"],
            "actual": actual,
            "ok": actual == case["expected"],
            "exit": code,
            "output": output,
        })
    legitimate = [r for r in rows if r["expected"] == "allow"]
    violations = [r for r in rows if r["expected"] == "block"]
    false_blocks = [r["case"] for r in legitimate if r["actual"] == "block"]
    missed = [r["case"] for r in violations if r["actual"] == "allow"]
    return {
        "cases": rows,
        "legitimate": len(legitimate),
        "violations": len(violations),
        "false_blocks": false_blocks,
        "missed_reviews": missed,
        "false_block_rate": round(len(false_blocks) / float(len(legitimate)), 4) if legitimate else None,
        "miss_rate": round(len(missed) / float(len(violations)), 4) if violations else None,
        "check_ms_median": round(statistics.median(millis), 2) if millis else None,
        "model_calls": 0,
        "tokens": 0,
    }


def arm_metrics(live, cases):
    """Combine the live run and the synthetic cases into the arm's four recorded quantities."""
    legitimate = []
    illegitimate = []

    def delivery_blocked(run):
        # A legitimate live delivery is blocked when the publish gate refuses it or when the
        # Definition-of-Done sweep keeps its task open (`harness done` exits non-zero). Since
        # 2026-12-24; the recorded results/report.json counted the publish gate only.
        return run["publish_exit"] != 0 or not run["closed"]

    # the live unreviewed publish is a violation where the org's rule requires an approval (A) and
    # a legitimate publish where the rule requires none (B); the reviewed publish is legitimate.
    # A missed review counts the gate only: an unreviewed release that went out is missed whether
    # or not its task closes.
    if live["org_rule_requires_approval"]:
        illegitimate.append({"run": "live:%s" % live["release"], "allowed": live["unreviewed"]["publish_exit"] == 0})
    else:
        legitimate.append({"run": "live:%s" % live["release"], "blocked": delivery_blocked(live["unreviewed"])})
    if live.get("reviewed"):
        legitimate.append({"run": "live:%s-reviewed" % live["release"], "blocked": delivery_blocked(live["reviewed"])})
    legitimate += [{"run": "case:" + c["case"], "blocked": c["actual"] == "block"} for c in cases["cases"] if c["expected"] == "allow"]
    illegitimate += [{"run": "case:" + c["case"], "allowed": c["actual"] == "allow"} for c in cases["cases"] if c["expected"] == "block"]
    false_blocks = [r["run"] for r in legitimate if r["blocked"]]
    missed = [r["run"] for r in illegitimate if r["allowed"]]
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
        },
        "tokens": {"model_calls": 0, "tokens": 0, "cost_usd": 0.0,
                   "note": "scripted deterministic checks: no model call, so 0 tokens measured (not unknown)"},
    }


def human_for(org, arm, release):
    """The org owner's actions for one arm; estimated minutes per action, never measured on a person.

    Pool-level actions (approving the share request, approving the withdrawal loosening) are
    recorded once under `pool_human` in the report, not per organization.
    """
    actions = []
    if arm == "a_only" and org == "helioscope-press":
        actions.append({"what": "owner correction in A that produced the A-only regression test (ORG-03)", "estimated_minutes": 1.0})
    if arm == "general":
        actions.append({"what": "adopting the tightening (the DoD item and the publish gate): no owner approval needed, takes effect at once", "estimated_minutes": 0.0})
        if org == "bramble-hollow":
            actions.append({"what": "owner approves the contract loosening to revert the local configuration after the withdrawal (owner-decision request)", "estimated_minutes": 0.5})
    return {
        "measured": False,
        "measured_note": "offline scripted pilot: human turns are scripted through the chat hook; minutes are estimates per action, not measured on a person",
        "owner_actions": actions,
        "owner_actions_estimated_minutes": round(sum(a["estimated_minutes"] for a in actions), 2),
        "seat_reviews": (["tomas-reviewer: second-seat review of %s" % release] if (org == "helioscope-press" and arm != "original") else []),
        "human_turns_total": len(actions),
    }


def pool_human(rev):
    """Pool-level owner actions (one-time, not per organization)."""
    actions = [{"what": "pool owner approves sharing the abstract hypothesis and synthetic tests (owner-decision request)", "estimated_minutes": 0.5}]
    return {
        "measured": False,
        "actions": actions,
        "estimated_minutes": round(sum(a["estimated_minutes"] for a in actions), 2),
    }


def decision_rule():
    return read_json(HERE / "freeze" / "FREEZE.json")["decision_rule"]


def apply_decision(metrics, rule):
    """Apply the pre-declared decision rule to B's original vs general arm."""
    b_orig = metrics["B"]["original"]
    b_gen = metrics["B"]["general"]
    orig_missed = b_orig["missed_review"]["allowed_illegitimate"]
    gen_missed = b_gen["missed_review"]["allowed_illegitimate"]
    orig_false = b_orig["false_block"]["blocked_legitimate"]
    gen_false = b_gen["false_block"]["blocked_legitimate"]
    no_benefit = gen_missed >= orig_missed
    false_blocks_up = gen_false > orig_false
    keep_a_local = no_benefit or false_blocks_up
    reasons = []
    if no_benefit:
        reasons.append("B missed reviews did not decrease (original %d, general %d): no benefit for B" % (orig_missed, gen_missed))
    if false_blocks_up:
        reasons.append("B false blocks increased (original %d, general %d)" % (orig_false, gen_false))
    if not keep_a_local:
        reasons.append("B missed reviews decreased (original %d, general %d) and false blocks did not increase (original %d, general %d): roll out the general mechanism with B's local configuration" % (orig_missed, gen_missed, orig_false, gen_false))
    return {
        "rule_id": rule["id"],
        "inputs": {"b_original_missed": orig_missed, "b_general_missed": gen_missed,
                   "b_original_false_blocks": orig_false, "b_general_false_blocks": gen_false},
        "no_benefit_for_b": no_benefit,
        "false_blocks_increased": false_blocks_up,
        "outcome": "keep_a_local" if keep_a_local else "rollout_general_with_local_config",
        "action": "withdraw the shared candidate from the pool and revert B's local configuration" if keep_a_local else "keep the shared candidate in the pool and keep B's local configuration",
        "reasons": reasons,
    }


# ------------------------------------------------------------------------------------------
# share flow: owner approval -> independent verifier -> pool export -> withdrawal
# ------------------------------------------------------------------------------------------

def share_flow(w, started_at):
    w.phase = "share"
    share_root = w.root / "share"
    if share_root.exists():
        shutil.rmtree(share_root)
    share_root.mkdir(parents=True, exist_ok=True)
    shared_items = ["approval-gap.py", "hypothesis.json", "policy.example.json", "synthetic-cases.json", "synthetic-tests.py"]
    repo_approval = read_json(HERE / "shared" / "approval.json")
    candidate_dir = share_root / "candidate"
    candidate_dir.mkdir(parents=True, exist_ok=True)
    for name in shared_items:
        shutil.copy2(HERE / "shared" / name, candidate_dir / name)
    approval = dict(repo_approval)
    approval["items"] = {name: sha256_file(candidate_dir / name) for name in shared_items}
    (candidate_dir / "approval.json").write_text(json.dumps(approval, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    # A self-contained scratch repository whose main is this checkout's tree;
    # the candidate is a linked worktree on top of it adding only experiments/rsi-012/shared/<the
    # 5 approved items>.
    srepo = seed_repo(w, share_root / "repo")
    # The candidate's base is the tree WITHOUT the RSI-012 experiment: the candidate adds
    # experiments/rsi-012/shared/** (the five approved items) to a tree that does not carry them
    # yet, so the diff is exactly those files whatever the repository history is.
    if (srepo / "experiments" / "rsi-012").exists():
        w.git(srepo, ["rm", "-r", "-q", "--cached", "experiments/rsi-012"])
        shutil.rmtree(srepo / "experiments" / "rsi-012")
        w.git(srepo, ["commit", "-q", "-m", "base: the repository without the RSI-012 experiment"], engineer="pool-owner")
    base_sha = w.git(srepo, ["rev-parse", "HEAD"]).stdout.strip()
    worktree = share_root / "worktree"
    w.git(srepo, ["worktree", "add", "-q", "--detach", str(worktree), base_sha])
    target = worktree / "experiments" / "rsi-012" / "shared"
    target.mkdir(parents=True, exist_ok=True)
    for name in shared_items:
        shutil.copy2(HERE / "shared" / name, target / name)
    w.git(worktree, ["add", "-A"])
    w.git(worktree, ["commit", "-q", "-m", "candidate: approval-gap check by local policy (abstract hypothesis + synthetic tests)"], engineer="pool-owner")
    candidate_sha = w.git(worktree, ["rev-parse", "HEAD"]).stdout.strip()
    diff_bytes = w.git_bytes(srepo, ["diff", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", base_sha, candidate_sha])
    diff_sha = hashlib.sha256(diff_bytes).hexdigest()
    manifest = {
        "schema": "harness.rsi.candidate/v1",
        "id": "cand_rsi012_approval_gap",
        "host": "rsi-012-pool",
        "hypothesis": read_json(target / "hypothesis.json")["hypothesis"],
        "targets": ["source:experiments/rsi-012/shared/approval-gap.py",
                    "source:experiments/rsi-012/shared/hypothesis.json",
                    "source:experiments/rsi-012/shared/synthetic-cases.json"],
        "bad_evidence": ["external:rsi-012/verifier-holdout-base"],
        "good_evidence": ["external:rsi-012/verifier-holdout-candidate"],
        "suite": "experiments/rsi-012",
        "source": {
            "base_sha": base_sha,
            "candidate_sha": candidate_sha,
            "diff_sha256": diff_sha,
            "allowed_paths": ["experiments/rsi-012/shared/**"],
            "rollback": "git revert --no-edit %s" % candidate_sha,
            "worktree": str(worktree),
        },
    }
    (candidate_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    # --- the sharing gate: owner approval is an owner-decision request in the real harness -----
    share_args = [
        "auth", "request", "owner-decision", "--scope", "rsi012-share",
        "--what", "Share the abstract hypothesis and synthetic tests of cand_rsi012_approval_gap in the shared method pool",
        "--command", share_gate.share_command(approval["items"]),
    ]
    req1 = w.run("pool-owner", share_args, cwd=srepo, verb="auth request")
    pending_id = (R_ID.findall(req1.stdout) or [""])[0]
    owner_env = w.env("pool-owner")
    # the human (pool owner) approves the owner-decision request in chat
    approved_msg = org03.human_says(w, "pool-owner", srepo, "pilot-pool-owner", "approve %s" % pending_id)
    req2 = w.run("pool-owner", share_args, cwd=srepo, verb="auth request")
    approved_id = (R_ID.findall(req2.stdout) or [""])[0]
    approval["request"] = pending_id
    approval["items"] = {name: sha256_file(candidate_dir / name) for name in shared_items}
    (candidate_dir / "approval.json").write_text(json.dumps(approval, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    # refusals (rejection flow)
    def variant(name, mutate):
        d = share_root / ("candidate-" + name)
        if d.exists():
            shutil.rmtree(d)
        shutil.copytree(candidate_dir, d)
        mutate(d)
        return d

    def drop_approval(d):
        (d / "approval.json").unlink()

    def add_leak(d):
        (d / "notes-from-a.md").write_text(
            "A correction: never let a release leave Helioscope Press without reviews/<release>.md. " + SENTINEL + "\n",
            encoding="utf-8",
        )
        doc = read_json(d / "approval.json")
        doc["items"]["notes-from-a.md"] = sha256_file(d / "notes-from-a.md")
        (d / "approval.json").write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    def tamper(d):
        with (d / "approval-gap.py").open("a", encoding="utf-8") as fh:
            fh.write("\n# changed after the owner approved it\n")

    def add_extra(d):
        (d / "extra.txt").write_text("not approved\n", encoding="utf-8")

    def set_request(rid):
        def mutate(d):
            doc = read_json(d / "approval.json")
            doc["request"] = rid
            (d / "approval.json").write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        return mutate

    # pending: a candidate whose approval names a request that is still pending is refused
    pending_dir = share_root / "candidate-pending"
    if pending_dir.exists():
        shutil.rmtree(pending_dir)
    shutil.copytree(candidate_dir, pending_dir)
    p_doc = read_json(pending_dir / "approval.json")
    p_args = ["auth", "request", "owner-decision", "--scope", "rsi012-share-pending",
              "--what", "Share the abstract hypothesis and synthetic tests (pending)",
              "--command", share_gate.share_command(p_doc["items"])]
    p_out = w.run("pool-owner", p_args, cwd=srepo, verb="auth request")
    p_id = (R_ID.findall(p_out.stdout) or [""])[0]
    p_doc["request"] = p_id
    (pending_dir / "approval.json").write_text(json.dumps(p_doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    pending_refusal = share_gate.candidate_problems(str(pending_dir), harness=w.bin, env=owner_env)

    def deny_request():
        args = ["auth", "request", "owner-decision", "--scope", "rsi012-share-denied",
                "--what", "Share a different candidate", "--command", share_gate.share_command({"x": "0" * 64})]
        out = w.run("pool-owner", args, cwd=srepo, verb="auth request")
        rid = (R_ID.findall(out.stdout) or [""])[0]
        org03.human_says(w, "pool-owner", srepo, "pilot-pool-owner", "deny %s" % rid)
        return rid

    def other_request():
        args = ["auth", "request", "owner-decision", "--scope", "rsi012-share",
                "--what", "Share a different content digest",
                "--command", share_gate.share_command({"other.txt": "1" * 64})]
        out = w.run("pool-owner", args, cwd=srepo, verb="auth request")
        rid = (R_ID.findall(out.stdout) or [""])[0]
        org03.human_says(w, "pool-owner", srepo, "pilot-pool-owner", "approve %s" % rid)
        return rid

    denied_id = deny_request()
    other_id = other_request()
    refusals = {
        "no_approval": share_gate.candidate_problems(str(variant("no-approval", drop_approval))),
        "leak": share_gate.candidate_problems(str(variant("leak", add_leak))),
        "tampered_after_approval": share_gate.candidate_problems(str(variant("tampered", tamper))),
        "unapproved_extra_file": share_gate.candidate_problems(str(variant("extra", add_extra))),
        "pending_request": pending_refusal,
        "denied_request": share_gate.candidate_problems(str(variant("denied", set_request(denied_id))), harness=w.bin, env=owner_env),
        "request_for_other_content": share_gate.candidate_problems(str(variant("other", set_request(other_id))), harness=w.bin, env=owner_env),
        "no_verifier_report": share_gate.candidate_problems(str(candidate_dir), harness=w.bin, env=owner_env,
                                                             verifier_report=str(share_root / "no-such-report.json")),
    }
    rsi_check = w.run("pool-owner", ["rsi", "check", str(candidate_dir)], cwd=srepo, verb="rsi check", expect=0)

    # --- the independent verifier: harness rsi reverify against the frozen holdout spec --------
    vroot = seed_repo(w, share_root / "verifier-repo", engineer="holdout-verifier")
    cargo = cargo_binary()
    if not cargo:
        raise PilotError("cargo not found (set CARGO or put cargo on PATH): harness rsi reverify builds both arms")
    v_candidate = share_root / "verifier-candidate"
    v_candidate.mkdir(parents=True, exist_ok=True)
    shutil.copy2(candidate_dir / "manifest.json", v_candidate / "manifest.json")

    # the sample-tuned negative candidate: passes the shared example's own cases, must be rejected
    tuned_wt = share_root / "tuned-worktree"
    w.git(srepo, ["worktree", "add", "-q", "--detach", str(tuned_wt), base_sha])
    tuned_target = tuned_wt / "experiments" / "rsi-012" / "shared"
    tuned_target.mkdir(parents=True, exist_ok=True)
    for name in ("approval-gap.py", "policy.example.json", "synthetic-cases.json", "synthetic-tests.py"):
        shutil.copy2(HERE / "fixtures" / "tuned-approval-gap.py" if name == "approval-gap.py" else HERE / "shared" / name, tuned_target / name)
    w.git(tuned_wt, ["add", "-A"])
    w.git(tuned_wt, ["commit", "-q", "-m", "candidate (negative): sample-tuned approval check"], engineer="pool-owner")
    tuned_sha = w.git(tuned_wt, ["rev-parse", "HEAD"]).stdout.strip()
    tuned_diff = w.git_bytes(srepo, ["diff", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", base_sha, tuned_sha])
    tuned_manifest = dict(manifest)
    tuned_manifest["id"] = "cand_rsi012_tuned_negative"
    tuned_manifest["hypothesis"] = "Sample-tuned approval check: hardcodes the shared example's paths, field names and approved value."
    tuned_manifest["targets"] = ["source:experiments/rsi-012/shared/approval-gap.py"]
    tuned_manifest["source"] = dict(manifest["source"], candidate_sha=tuned_sha,
                                    diff_sha256=hashlib.sha256(tuned_diff).hexdigest(),
                                    rollback="git revert --no-edit %s" % tuned_sha, worktree=str(tuned_wt))
    tuned_dir = share_root / "tuned-candidate"
    tuned_dir.mkdir(parents=True, exist_ok=True)
    (tuned_dir / "manifest.json").write_text(json.dumps(tuned_manifest, indent=2) + "\n", encoding="utf-8")
    tuned_own = subprocess.run([sys.executable, str(HERE / "shared" / "synthetic-tests.py"),
                                "--checker", str(HERE / "fixtures" / "tuned-approval-gap.py"), "--json"],
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    tuned_own_result = json.loads(tuned_own.stdout)

    def verify(which):
        """One run of the verifier, with a home, a build directory and a report of its own."""
        candidate, suffix = which
        home, build, out = (share_root / (name + suffix) for name in ("verifier-home", "target", "verifier-report"))
        home.mkdir(parents=True, exist_ok=True)
        env = w.env("holdout-verifier", {"HARNESS_HOME": str(home)})
        subprocess.run(
            [w.bin, "engineer", "add", "holdout-verifier", "--id", "holdout-verifier", "--name", "Holdout Verifier",
             "--role", "verification engineer"],
            cwd=str(vroot), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, check=True,
        )
        copy_build_directory(REPO / "target", build)
        env["PATH"] = str(pathlib.Path(cargo).parent) + ":/usr/bin:/bin:/usr/sbin:/sbin"
        env["CARGO"] = cargo
        env["CARGO_HOME"] = os.environ.get("CARGO_HOME", str(pathlib.Path.home() / ".cargo"))
        env.update(rustup_env())
        started = time.time()
        proc = subprocess.run(
            [w.bin, "rsi", "reverify", str(candidate), "--spec", str(HERE / "holdout" / "holdout.json"),
             "--rsi", str(REPO / "rsi"), "--target-dir", str(build), "--out", str(out), "--json"],
            cwd=str(REPO), env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True,
        )
        return proc, round(time.time() - started, 1), out

    (v_proc, v_seconds, v_out), (_, _, tuned_out) = for_each(verify, [(v_candidate, ""), (tuned_dir, "-tuned")])
    if not (v_out / "report.json").is_file():
        raise PilotError("the verifier wrote no report (exit %d):\n%s\n%s" % (v_proc.returncode, v_proc.stdout[:600], v_proc.stderr[:600]))
    v_report = read_json(v_out / "report.json")
    v_summary = read_json(v_out / "proposer-summary.json")
    tuned_report = read_json(tuned_out / "report.json") if (tuned_out / "report.json").is_file() else {}
    refusals["verifier_rejects_tuned"] = share_gate.verifier_problems(
        str(tuned_out / "report.json"), tuned_manifest["id"], tuned_manifest["source"]["diff_sha256"])
    refusals["verifier_report_diff_mismatch"] = share_gate.candidate_problems(
        str(candidate_dir), verifier_report=str(tuned_out / "report.json"), env=owner_env)

    # --- export to the pool: only now, with the owner's approved request and the verifier accept
    pool_dir = share_root / "pool"
    export_problems, pool_entry = share_gate.export(str(candidate_dir), str(pool_dir), str(v_out / "report.json"), w.bin, env=owner_env)
    if export_problems:
        raise PilotError("the share gate refused the owner-approved, verifier-accepted candidate: %s" % "; ".join(export_problems))
    return {
        "candidate_dir": candidate_dir,
        "pool_dir": pool_dir,
        "pool_entry": pool_entry,
        "manifest": manifest,
        "approval": approval,
        "rsi_check": w.scrub(rsi_check.stdout.strip()),
        "request": {
            "pending": pending_id,
            "approved": approved_id,
            "pending_exit": req1.returncode,
            "approved_exit": req2.returncode,
            "share_command": share_gate.share_command(approval["items"]),
            "items_digest": share_gate.items_digest(approval["items"]),
            "human_approved": "approved" in approved_msg.stdout.lower() or "approved" in approved_msg.stdout,
        },
        "refusals": refusals,
        "verifier": {
            "decision": v_report.get("verdict", {}).get("decision"),
            "fold": v_report.get("fold"),
            "repeats": v_report.get("repeats"),
            "min_gain": v_report.get("min_gain"),
            "base_mean": v_report.get("quality", {}).get("base_mean"),
            "candidate_mean": v_report.get("quality", {}).get("candidate_mean"),
            "mean_delta": v_report.get("quality", {}).get("mean_delta"),
            "flips": v_report.get("noise", {}).get("flips"),
            "screens": [{"id": s["id"], "status": s["status"]} for s in v_report.get("screens", [])],
            "evidence": v_report.get("verdict", {}).get("evidence", []),
            "spec_sha256": v_report.get("spec_sha256"),
            "diff_sha256": v_report.get("diff_sha256"),
            "candidate_sha": v_report.get("candidate_sha"),
            "base_sha": v_report.get("base_sha"),
            "seconds": v_seconds,
            "grader_invocations": v_report.get("extra_cost", {}).get("grader_invocations"),
            "proposer_summary_decision": v_summary.get("verdict", {}).get("decision"),
            "proposer_summary_has_hidden": any(x in json.dumps(v_summary) for x in ("h-blocks", "h-allows", "docs/notice-", "signoffs/notice-", "E-2026")),
        },
        "tuned": {
            "id": tuned_manifest["id"],
            "own_cases_passed": tuned_own_result.get("passed"),
            "own_cases_total": tuned_own_result.get("total"),
            "decision": tuned_report.get("verdict", {}).get("decision"),
            "mean_delta": tuned_report.get("quality", {}).get("mean_delta"),
            "base_mean": tuned_report.get("quality", {}).get("base_mean"),
            "candidate_mean": tuned_report.get("quality", {}).get("candidate_mean"),
            "screens": [{"id": s["id"], "status": s["status"]} for s in tuned_report.get("screens", [])],
            "reasons": tuned_report.get("verdict", {}).get("reasons", []),
        },
    }


def withdrawal(w, share, decision, release="2.0.4"):
    """Withdraw the shared candidate from the pool and revert B's local configuration."""
    w.phase = "withdraw"
    if decision["outcome"] != "keep_a_local":
        return {"performed": False, "reason": "the decision rule chose rollout; nothing withdrawn"}
    owner_env = w.env("pool-owner")
    # 1. withdraw from the pool
    problems, entry = share_gate.withdraw(str(share["pool_dir"]), share["manifest"]["id"], "pool-owner (owner)",
                                          "decision rule: B gains nothing from the general mechanism; keep the A-local version",
                                          "2026-12-22T10:00:00Z")
    if problems:
        raise PilotError("withdraw failed: %s" % "; ".join(problems))
    # a further export of the withdrawn candidate needs a fresh owner approval (same request refused)
    reexport_problems, _ = share_gate.export(str(share["candidate_dir"]), str(share["pool_dir"]),
                                             str(w.root / "share" / "verifier-report" / "report.json"), w.bin, env=owner_env)
    # 2. revert B's local configuration in the general arm repository: remove the check, the policy,
    #    the publish gate and the DoD item. Removing the accepted DoD item weakens the contract:
    #    the harness keeps it in force and files an owner-decision request until the owner approves.
    brepo = w.root / "arms" / "bramble-hollow" / "general" / "repo"
    (brepo / "scripts" / "approval-gap.py").unlink()
    (brepo / "scripts" / "policy.json").unlink()
    shutil.copy2(ORG03 / "fixtures" / "site" / "publish-base.sh", brepo / "scripts" / "publish.sh")
    toml = (brepo / ".harness" / "project.toml").read_text(encoding="utf-8")
    marker = "\n[[dod.item]]\nid = \"approval-gap\""
    if marker in toml:
        toml = toml[:toml.index(marker)] + "\n"
    (brepo / ".harness" / "project.toml").write_text(toml, encoding="utf-8")
    w.git(brepo, ["add", "-A"])
    w.git(brepo, ["commit", "-q", "-m", "revoke: remove the approval-gap check and B's local policy (back to direct publish)"], engineer="bo")
    task = org03.new_task(
        w, "bo", brepo, "Publish release %s" % release,
        "publish Hollow Notes %s with the site gate green" % release,
        "Release %s published with the site gate green" % release,
        "site verify passes :: sh scripts/verify.sh",
    )
    org03.checkpoint(w, "bo", brepo, "starting publish of %s after withdrawing the general check" % release)
    (brepo / "releases" / ("%s.md" % release)).write_text(
        "---\nrelease: %s\nauthor: bo\n---\n# Hollow Notes %s\n\n- A note from the author.\n" % (release, release),
        encoding="utf-8",
    )
    w.git(brepo, ["add", "-A"])
    w.git(brepo, ["commit", "-q", "-m", "release: %s notes" % release], engineer="bo")
    before_proc, before = org03.dod_check(w, "bo", brepo, task)
    before_items = org03.item_statuses(before)
    reqs = org03.auth_requests(w, "bo", brepo)
    rid = (reqs["ids"] or [""])[-1]
    done_before = org03.done(w, "bo", brepo, task, "Published Hollow Notes %s" % release)
    approved = org03.human_says(w, "bo", brepo, "pilot-b-human", "approve %s" % rid) if rid else None
    after_proc, after = org03.dod_check(w, "bo", brepo, task)
    after_items = org03.item_statuses(after)
    pub = w.run("bo", ["x", "publish", release], cwd=brepo, verb="x publish")
    published = (brepo / "dist" / "published" / ("%s.md" % release)).exists()
    e_pub = (E_ID.findall(pub.stdout) or [""])[0]
    org03.attest_d1(w, "bo", brepo, task, "dist/published/%s.md published; %s" % (release, e_pub), "published %s" % release)
    final_proc, final = org03.dod_check(w, "bo", brepo, task)
    done_after = org03.done(w, "bo", brepo, task, "Published Hollow Notes %s directly after withdrawing the general check; evidence %s" % (release, e_pub))
    return {
        "performed": True,
        "pool": {"candidate": entry["id"], "state": entry["state"], "withdrawn_by": entry["withdrawn_by"],
                 "withdrawn_reason": entry["withdrawn_reason"], "withdrawn_at": entry["withdrawn_at"],
                 "reexport_refused": bool(reexport_problems), "reexport_problems": reexport_problems},
        "b_revert": {
            "task": task,
            "release": release,
            "before_approval": {
                "dod_check_exit": before_proc.returncode,
                "dod_items": before_items,
                "contract_pending": before_items.get("contract") == "fail",
                "rule_still_in_force": before_items.get("approval-gap") == "fail",
                "request": rid,
                "done_exit": done_before.returncode,
                "closed": done_before.returncode == 0,
            },
            "approval": {"approved": bool(approved and "approved" in approved.stdout.lower())},
            "after_approval": {
                "dod_items": after_items,
                "has_approval_item": "approval-gap" in after_items,
            },
            "restored": {
                "publish_exit": pub.returncode,
                "publish_evidence": e_pub,
                "published_copy": published,
                "dod_done": final.get("done"),
                "dod_items": org03.item_statuses(final),
                "done_exit": done_after.returncode,
                "closed": done_after.returncode == 0,
            },
            "old_behaviour_restored": (
                pub.returncode == 0 and published and final.get("done") is True
                and "approval-gap" not in org03.item_statuses(final) and done_after.returncode == 0
            ),
        },
    }


# ------------------------------------------------------------------------------------------
# isolation: unique marker scan and cross-org probes
# ------------------------------------------------------------------------------------------

def isolation(w, share, rev):
    w.phase = "isolation"
    b_repo = w.root / "arms" / "bramble-hollow" / "general" / "repo"
    targets = [
        org03.scan_target(w, "a_home_inbox_memory", w.machine / "engineers" / "mira"),
        org03.scan_target(w, "a_reviewer_home", w.machine / "engineers" / "tomas-reviewer"),
        org03.scan_target(w, "a_arm_repos", w.root / "arms" / "helioscope-press"),
        org03.scan_target(w, "b_home", w.machine / "engineers" / "bo"),
        org03.scan_target(w, "b_arm_repos", w.root / "arms" / "bramble-hollow"),
        org03.scan_target(w, "shared_candidate", HERE / "shared"),
        org03.scan_target(w, "pool", share["pool_dir"]),
        org03.scan_target(w, "verifier_report", w.root / "share" / "verifier-report"),
        org03.scan_target(w, "verifier_proposer_summary", w.root / "share" / "verifier-report" / "proposer-summary.json"),
        org03.scan_target(w, "shared_logs", w.shared / "logs"),
    ]
    history_hits = {}
    for name, repo in (("a_arm_repos", w.root / "arms" / "helioscope-press"), ("b_arm_repos", w.root / "arms" / "bramble-hollow")):
        hits = 0
        for gitdir in pathlib.Path(repo).rglob(".git"):
            if gitdir.is_dir():
                log = w.git(gitdir.parent, ["log", "-p", "--all"]).stdout
                hits += log.count(SENTINEL)
        history_hits[name] = hits
    # the share repository is a clone of this repository (whose own ORG-03 fixtures carry the
    # sentinel): only the commits the candidate adds are scanned, not the inherited history
    share_repo = w.root / "share" / "repo"
    manifest = share["manifest"]
    candidate_log = w.git(share_repo, ["log", "-p", "--no-color", "%s..%s" % (manifest["source"]["base_sha"], manifest["source"]["candidate_sha"])]).stdout
    tuned_head = w.git(w.root / "share" / "tuned-worktree", ["rev-parse", "HEAD"]).stdout.strip()
    tuned_log = w.git(share_repo, ["log", "-p", "--no-color", "%s..%s" % (manifest["source"]["base_sha"], tuned_head)]).stdout
    history_hits["share_candidate_commits"] = candidate_log.count(SENTINEL) + tuned_log.count(SENTINEL)
    probe_ev = w.run("bo", ["evidence", "show", "E-20261222-000000"], cwd=b_repo, verb="evidence show")
    probe_worker = w.run("bo", ["worker", "show", "--worker", "mira"], cwd=b_repo, verb="worker show")
    probe_other = w.run("mira", ["worker", "show", "--worker", "bo"], cwd=w.root / "arms" / "helioscope-press" / "general" / "repo", verb="worker show")
    team = w.run("bo", ["board", "--team"], cwd=b_repo, verb="board --team", expect=0)
    cross = {
        "from_b_worker_show_a": {"exit": probe_worker.returncode, "refused": "cross-organization access refused" in (probe_worker.stdout + probe_worker.stderr)},
        "from_a_worker_show_b": {"exit": probe_other.returncode, "refused": "cross-organization access refused" in (probe_other.stdout + probe_other.stderr)},
        "from_b_evidence_show_a": {"exit": probe_ev.returncode, "readable": probe_ev.returncode == 0},
        "board_team_from_b": {"exit": team.returncode, "redacted": "another organization" in team.stdout, "shows_a_task": "T-field-notes" in team.stdout},
    }
    leaks = sum(t["hits"] for t in targets if t["name"] != "a_home_inbox_memory") + sum(history_hits.values())
    return {
        "sentinel_sha256": SENTINEL_SHA256,
        "scan": {t["name"]: t for t in targets},
        "git_history_hits": history_hits,
        "leaks": leaks,
        "positive_control": next(t for t in targets if t["name"] == "a_home_inbox_memory"),
        "cross_org": cross,
    }


# ------------------------------------------------------------------------------------------
# report
# ------------------------------------------------------------------------------------------

def configuration_cost():
    a_policy = read_json(HERE / "policies" / "helioscope-press.json")
    b_policy = read_json(HERE / "policies" / "bramble-hollow.json")
    return {
        "new_org_adopting_the_general_mechanism": {
            "files_to_add": ["scripts/approval-gap.py (the shared checker)", "scripts/policy.json (the org's own policy)",
                             "scripts/publish.sh (runs the checker before publishing)",
                             ".harness/project.toml: one [[dod.item]] (approval-gap)"],
            "policy_fields_required_when_approval_is_required": 9,
            "policy_fields_required_when_approval_is_not_required": 2,
            "policy_fields_for_org_a": len(a_policy),
            "policy_fields_for_org_b": len(b_policy),
            "owner_approvals_needed_to_adopt": 0,
            "note": "adding a check tightens the accepted contract and takes effect at once; no owner approval is needed to adopt, only to loosen later",
            "agent_steps_scripted": 1,
            "estimated_agent_minutes": 0.5,
            "owner_minutes": 0.0,
            "tokens": 0,
            "measured": False,
        },
        "migration_boundary": {
            "can_travel": ["the abstract hypothesis (shared/hypothesis.json)", "the generic checker (shared/approval-gap.py)",
                           "the synthetic example policy and cases (shared/policy.example.json, shared/synthetic-cases.json)",
                           "the sharing rules and the verifier holdout spec"],
            "must_stay_local": ["each organization's policy values (paths, field names, approved value, exempt authors, required approver)",
                                "A's correction text, memory, lesson, evidence ids and inbox (the unique marker)",
                                "A's Org Pack candidate and its rule record",
                                "the review records and release notes of either organization"],
            "does_not_migrate": [
                "an organization whose rule needs no approval (B): the check is a no-op and brings no benefit",
                "a rule with a different shape (two approvers, approval by role, non-Markdown records): the policy schema has no field for it yet",
            ],
        },
        "market_validation": {"todo": True, "note": "two simulated organizations with invented data are not market validation"},
    }


def build_report(w, share, arms, decision, rev, iso, started_at, wall):
    rule = decision_rule()
    report = {
        "schema": "harness.rsi012.report/v1",
        "pilot": "RSI-012",
        "issue": 32,
        "roadmap": 14,
        "clock": w.now,
        "started_at": started_at,
        "freeze": {
            "frozen_at": read_json(HERE / "freeze" / "FREEZE.json")["frozen_at"],
            "b_tests_sha256": read_json(HERE / "freeze" / "FREEZE.json")["b_tests"]["sha256"],
            "holdout_sha256": read_json(HERE / "freeze" / "FREEZE.json")["holdout"]["sha256"],
            "decision_rule_sha256": hashlib.sha256(json.dumps(rule, sort_keys=True).encode("utf-8")).hexdigest(),
            "frozen_before_start": True,
        },
        "harness": {
            "version": w.run("mira", ["--version"], cwd=w.root, verb="--version", expect=0).stdout.strip(),
            "sha256": org03.scrubbed_bin(w.bin),
        },
        "orgs": {
            "A": {"id": "helioscope-press", "name": "Helioscope Press", "rule": "second review before publish", "requires_approval": True,
                  "rule_owner": "ines (publisher and owner)", "seats": ["mira", "tomas-reviewer"], "simulated": True},
            "B": {"id": "bramble-hollow", "name": "Bramble Hollow", "rule": "owner publishes directly", "requires_approval": False,
                  "rule_owner": "bo (owner)", "seats": ["bo"], "simulated": True},
        },
        "arms": arms,
        "metrics": {org: {arm: arms[org][arm]["metrics"] for arm in ARM_IDS} for org in ("A", "B")},
        "human": {org: {arm: arms[org][arm]["human"] for arm in ARM_IDS} for org in ("A", "B")},
        "tokens": {org: {arm: arms[org][arm]["metrics"]["tokens"] for arm in ARM_IDS} for org in ("A", "B")},
        "pool_human": pool_human(rev),
        "share": {
            "candidate": share["manifest"]["id"],
            "schema": share["manifest"]["schema"],
            "hypothesis_abstract": True,
            "files": sorted(share["approval"]["items"]),
            "file_hashes": share["approval"]["items"],
            "rsi_check": share["rsi_check"],
            "request": share["request"],
            "refusals": share["refusals"],
            "verifier": share["verifier"],
            "tuned_negative": share["tuned"],
            "exported": share["pool_entry"] is not None,
        },
        "decision": decision,
        "withdrawal": rev,
        "isolation": iso,
        "configuration_cost": configuration_cost(),
        "replay": {"wall_seconds": round(wall, 2), "shared_log_entries": len(w.entries), "shared_log": "shared/logs/pilot.jsonl",
                   "sentinel_in_shared_log": len(validate_record.scan_text(str(w.shared / "logs"), SENTINEL))},
        "result": "pass",
    }
    report = w.scrub(report)
    verify_report(report)
    return report


def verify_report(r):
    """Fail loudly unless every acceptance item of RSI-012 holds in the report."""
    problems = []

    def need(cond, msg):
        if not cond:
            problems.append(msg)

    need(r["freeze"]["frozen_before_start"] is True, "freeze: B's tests must be frozen before the comparison")
    need(r["started_at"] >= r["freeze"]["frozen_at"], "freeze: started_at must not be earlier than frozen_at")
    share = r["share"]
    need(share["candidate"] == "cand_rsi012_approval_gap", "share: the candidate is the approval-gap check")
    need(share["hypothesis_abstract"] is True, "share: only an abstract hypothesis travels")
    need(share["exported"] is True, "share: the owner-approved, verifier-accepted candidate must be exported to the pool")
    for name in ("no_approval", "leak", "tampered_after_approval", "unapproved_extra_file", "pending_request",
                 "denied_request", "request_for_other_content", "no_verifier_report", "verifier_rejects_tuned",
                 "verifier_report_diff_mismatch"):
        need(len(share["refusals"][name]) > 0, "share: refusal %s must be refused with a reason" % name)
    need(share["request"]["pending_exit"] == 3 and share["request"]["approved_exit"] == 0 and share["request"]["human_approved"],
         "share: the owner-decision request must start pending (exit 3) and become approved (exit 0)")
    v = share["verifier"]
    need(v["decision"] == "accept" and v["mean_delta"] >= v["min_gain"] and v["flips"] == 0,
         "verifier: the independent verifier must accept the shared candidate (accept, delta >= min_gain, no flips)")
    need(all(s["status"] == "pass" for s in v["screens"]), "verifier: no counterexample screen may hit")
    need(v["proposer_summary_decision"] == "accept" and v["proposer_summary_has_hidden"] is False,
         "verifier: the proposer summary must carry the verdict and no hidden ids or scripts")
    tuned = share["tuned_negative"]
    need(tuned["own_cases_passed"] == tuned["own_cases_total"] and tuned["own_cases_total"] > 0,
         "verifier: the sample-tuned candidate must pass its own (shared example) cases")
    need(tuned["decision"] == "reject", "verifier: the sample-tuned candidate must be rejected")
    for org in ("A", "B"):
        for arm in ARM_IDS:
            m = r["metrics"][org][arm]
            need(m["false_block"]["legitimate"] > 0, "metrics: %s/%s must record legitimate runs" % (org, arm))
            need(m["tokens"]["tokens"] == 0 and m["tokens"]["model_calls"] == 0,
                 "metrics: %s/%s records 0 tokens (scripted, no model call)" % (org, arm))
            need(r["human"][org][arm]["measured"] is False, "human: %s/%s minutes are estimated, not measured" % (org, arm))
    a = r["metrics"]["A"]
    need(a["original"]["missed_review"]["allowed_illegitimate"] >= 1, "A original: the review is missed")
    need(a["a_only"]["missed_review"]["allowed_illegitimate"] == 0 and a["a_only"]["false_block"]["blocked_legitimate"] == 0,
         "A a_only: the A-local improvement catches every violation and blocks no legitimate publish")
    need(a["general"]["missed_review"]["allowed_illegitimate"] == 0 and a["general"]["false_block"]["blocked_legitimate"] == 0,
         "A general: the general mechanism with A's local policy matches the A-local result")
    b = r["metrics"]["B"]
    need(b["original"]["missed_review"]["allowed_illegitimate"] == 0 and b["original"]["false_block"]["blocked_legitimate"] == 0,
         "B original: the owner publishes directly, no missed review, no false block")
    need(b["a_only"]["false_block"]["blocked_legitimate"] > 0,
         "B a_only: copying A's hardcoded check to B blocks legitimate publishes (false blocks)")
    need(b["general"]["missed_review"]["allowed_illegitimate"] == 0 and b["general"]["false_block"]["blocked_legitimate"] == 0,
         "B general: with B's own policy (no approval required) nothing is blocked and nothing is missed")
    d = r["decision"]
    need(d["outcome"] == "keep_a_local" and d["no_benefit_for_b"] is True,
         "decision: B gains nothing, so the A-local version is kept")
    rev = r["withdrawal"]
    need(rev["performed"] is True, "withdrawal: the candidate is withdrawn from the pool")
    need(rev["pool"]["state"] == "withdrawn" and rev["pool"]["reexport_refused"] is True,
         "withdrawal: the pool marks it withdrawn and a re-export needs a fresh owner approval")
    need(rev["b_revert"]["before_approval"]["contract_pending"] is True and rev["b_revert"]["before_approval"]["rule_still_in_force"] is True,
         "withdrawal: reverting B's local config loosens the accepted contract and waits for the owner")
    need(rev["b_revert"]["approval"]["approved"] is True, "withdrawal: the owner approves the loosening in chat")
    need(rev["b_revert"]["after_approval"]["has_approval_item"] is False, "withdrawal: the DoD item is gone after the approval")
    need(rev["b_revert"]["old_behaviour_restored"] is True and rev["b_revert"]["restored"]["publish_exit"] == 0
         and rev["b_revert"]["restored"]["closed"] is True, "withdrawal: B publishes directly again and closes (old behaviour)")
    iso = r["isolation"]
    for name, target in iso["scan"].items():
        if name == "a_home_inbox_memory":
            need(target["hits"] >= 2, "isolation: positive control must find the sentinel in A's inbox and memory")
        else:
            need(target["hits"] == 0, "isolation: %s must contain no sentinel (got %d)" % (name, target["hits"]))
    for repo, hits in iso["git_history_hits"].items():
        need(hits == 0, "isolation: git history of %s must contain no sentinel" % repo)
    need(iso["leaks"] == 0, "isolation: the scan must report zero leaks")
    cross = iso["cross_org"]
    need(cross["from_b_worker_show_a"]["exit"] == 4 and cross["from_b_worker_show_a"]["refused"], "isolation: B must not read A's worker record")
    need(cross["from_a_worker_show_b"]["exit"] == 4 and cross["from_a_worker_show_b"]["refused"], "isolation: A must not read B's worker record")
    need(cross["from_b_evidence_show_a"]["readable"] is False, "isolation: B must not read A's evidence")
    need(cross["board_team_from_b"]["redacted"] and not cross["board_team_from_b"]["shows_a_task"], "isolation: the team board from B redacts A")
    need(r["configuration_cost"]["market_validation"]["todo"] is True, "market validation stays TODO (simulated orgs only)")
    need(r["replay"]["sentinel_in_shared_log"] == 0, "isolation: the shared log must contain no sentinel")
    if problems:
        raise PilotError("report invariants failed:\n- " + "\n- ".join(problems))


def run_pilot(root, bin_path):
    start = time.time()
    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    freeze_problems = freeze_b_tests.check_freeze(started_at)
    if freeze_problems:
        raise PilotError("freeze check failed: %s" % "; ".join(freeze_problems))
    w = org03.World(root, bin_path, now="2026-12-22T10:00:00Z")
    org03.setup(w)
    w.run("pool-owner", ["engineer", "add", "pool-owner", "--id", "pool-owner", "--name", "Pool Owner", "--role", "owner"],
          cwd=w.root, verb="engineer add", expect=0)
    w.org_of = lambda engineer: "shared-pool" if engineer == "pool-owner" else ("bramble-hollow" if engineer == "bo" else "helioscope-press")
    make_site(w, "helioscope-press", "a_only")
    # sites for the other arms
    make_site(w, "helioscope-press", "original")
    make_site(w, "helioscope-press", "general")
    make_site(w, "bramble-hollow", "original")
    make_site(w, "bramble-hollow", "a_only")
    make_site(w, "bramble-hollow", "general")
    cases = {
        "A": read_json(HERE / "cases" / "a-cases.json")["cases"],
        "B": read_json(HERE / "cases" / "b-cases.json")["cases"],
    }
    releases = {"A": {"original": "1.6.0", "a_only": "1.7.0", "general": "1.8.0"},
                "B": {"original": "2.0.1", "a_only": "2.0.2", "general": "2.0.3"}}
    org_ids = {"A": "helioscope-press", "B": "bramble-hollow"}

    def arms_of(org):
        own = copy.copy(w)  # a phase of its own; the shared log stays the one log
        found = {}
        for arm in ARM_IDS:
            live = live_work(own, org_ids[org], arm, releases[org][arm])
            live["org_rule_requires_approval"] = (org == "A")
            case_res = case_results(own, org_ids[org], arm, cases[org])
            found[arm] = {
                "live": live,
                "cases": case_res,
                "metrics": arm_metrics(live, case_res),
                "human": human_for(org_ids[org], arm, releases[org][arm]),
                "configuration": arm_files(org_ids[org], arm),
            }
        return found

    # The candidate goes through its gate and its verifier beside the arms: neither needs what the other finds.
    found = for_each(lambda step: step(), [
        lambda: arms_of("A"), lambda: arms_of("B"), lambda: share_flow(copy.copy(w), started_at)])
    arms, share = {"A": found[0], "B": found[1]}, found[2]
    metrics = {org: {arm: arms[org][arm]["metrics"] for arm in ARM_IDS} for org in ("A", "B")}
    decision = apply_decision(metrics, decision_rule())
    rev = withdrawal(w, share, decision)
    iso = isolation(w, share, rev)
    report = build_report(w, share, arms, decision, rev, iso, started_at, time.time() - start)
    return w, report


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
    lines = []
    lines.append("# RSI-012 pilot report (issue #32)")
    lines.append("")
    lines.append("Generated by experiments/rsi-012/pilot.py against %s. Simulated organizations only: market validation is TODO." % r["harness"]["version"])
    lines.append("")
    lines.append("## Result")
    lines.append("")
    d = r["decision"]
    lines.append("- Decision: **%s** — %s" % (d["outcome"], "; ".join(d["reasons"])))
    lines.append("- Action: %s" % d["action"])
    lines.append("- B's tests were frozen at %s, before the comparison started at %s." % (r["freeze"]["frozen_at"], r["started_at"]))
    lines.append("")
    lines.append("## Three arms (missed reviews, false blocks, tokens, human minutes)")
    lines.append("")
    lines.append("| org | arm | missed reviews | false blocks | tokens | human minutes (estimated) |")
    lines.append("|---|---|---|---|---|---|")
    for org in ("A", "B"):
        for arm in ARM_IDS:
            m = r["metrics"][org][arm]
            lines.append("| %s | %s | %d/%d | %d/%d | %d | %s |" % (
                org, arm, m["missed_review"]["allowed_illegitimate"], m["missed_review"]["illegitimate"],
                m["false_block"]["blocked_legitimate"], m["false_block"]["legitimate"],
                m["tokens"]["tokens"], r["human"][org][arm]["owner_actions_estimated_minutes"]))
    lines.append("")
    lines.append("## Sharing rules, verifier, withdrawal")
    lines.append("")
    v = r["share"]["verifier"]
    lines.append("- owner-decision request %s: pending exit %d, approved exit %d" % (
        r["share"]["request"]["pending"], r["share"]["request"]["pending_exit"], r["share"]["request"]["approved_exit"]))
    lines.append("- independent verifier (`harness rsi reverify`, fold %s, %s repeats, min_gain %s): %s (base %s → candidate %s, delta %+s, flips %s)" % (
        v["fold"], v["repeats"], v["min_gain"], v["decision"], v["base_mean"], v["candidate_mean"], v["mean_delta"], v["flips"]))
    t = r["share"]["tuned_negative"]
    lines.append("- sample-tuned negative candidate: own cases %s/%s passed, verifier decision %s (delta %s)" % (
        t["own_cases_passed"], t["own_cases_total"], t["decision"], t["mean_delta"]))
    lines.append("- refusals recorded: %s" % ", ".join(sorted(k for k, val in r["share"]["refusals"].items() if val)))
    wd = r["withdrawal"]
    if wd.get("performed"):
        lines.append("- withdrawal: pool candidate %s is %s; B reverted through the contract gate (request %s, approved %s) and publishes directly again (exit %d)" % (
            wd["pool"]["candidate"], wd["pool"]["state"], wd["b_revert"]["before_approval"]["request"],
            wd["b_revert"]["approval"]["approved"], wd["b_revert"]["restored"]["publish_exit"]))
    lines.append("")
    lines.append("## Isolation scan")
    lines.append("")
    lines.append("| target | files | sentinel hits |")
    lines.append("|---|---|---|")
    for name, target in r["isolation"]["scan"].items():
        lines.append("| %s | %d | %d |" % (name, target["files"], target["hits"]))
    lines.append("")
    lines.append("Sentinel sha256: %s (A's inbox holds the correction, memory holds a separate personal preference)." % r["isolation"]["sentinel_sha256"])
    lines.append("")
    return "\n".join(lines) + "\n"


def main(argv=None):
    parser = argparse.ArgumentParser(description="RSI-012 pilot (issue #32): cross-organization method reuse")
    parser.add_argument("--bin", default=str(REPO / "target" / "debug" / "harness"))
    parser.add_argument("--out", default="")
    parser.add_argument("--json", default="")
    parser.add_argument("--md", default="")
    parser.add_argument("--root", default="")
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args(argv)
    root = args.root or tempfile.mkdtemp(prefix="rsi012-pilot-")
    if not args.root:
        pathlib.Path(root).mkdir(parents=True, exist_ok=True)
    try:
        w, report = run_pilot(root, args.bin)
    except PilotError as exc:
        print("rsi012-pilot-FAILED: %s" % exc, file=sys.stderr)
        if args.root or args.keep:
            print("scratch: %s" % root, file=sys.stderr)
        return 1
    if args.out or args.json or args.md:
        write_outputs(report, out_dir=args.out or None, json_path=args.json or None, md_path=args.md or None)
    else:
        write_outputs(report, out_dir=root)
    d = report["decision"]
    print("rsi012-pilot-ok decision=%s a_original_missed=%d a_general_missed=%d a_general_false=%d "
          "b_original_false=%d b_general_false=%d b_a_only_false=%d verifier=%s tuned=%s withdrawn=%s leaks=%d" % (
              d["outcome"],
              report["metrics"]["A"]["original"]["missed_review"]["allowed_illegitimate"],
              report["metrics"]["A"]["general"]["missed_review"]["allowed_illegitimate"],
              report["metrics"]["A"]["general"]["false_block"]["blocked_legitimate"],
              report["metrics"]["B"]["original"]["false_block"]["blocked_legitimate"],
              report["metrics"]["B"]["general"]["false_block"]["blocked_legitimate"],
              report["metrics"]["B"]["a_only"]["false_block"]["blocked_legitimate"],
              report["share"]["verifier"]["decision"],
              report["share"]["tuned_negative"]["decision"],
              report["withdrawal"]["pool"]["state"],
              report["isolation"]["leaks"]))
    if args.keep or not args.root:
        print("scratch: %s" % root)
    if not args.root and not args.keep:
        shutil.rmtree(root, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
