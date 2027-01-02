#!/usr/bin/env python3
"""ORG-X1 (#159): build a synthetic organization home with the real harness binary, export an
Org Pack bundle from it, import the bundle into an empty workspace, replay its regression cases,
and check the refusals and idempotency.

What the run does, in order:

  1. Build the source organization home (Starling Press, a synthetic org) in a scratch
     `HARNESS_HOME` with the real binary: engineer, worker record, a task, baseline evidence with
     raw logs and sensitive-looking text, an inbox correction, a lesson, a task close with an old
     pass verdict, an owner-decision approval, a grant record — plus the org's pack source under
     `org-pack/` (acceptance contract, rule, check, regression cases, approval record) copied from
     `fixtures/`. Nothing here touches the real `~/.harness`.
  2. Export the Org Pack bundle (`export_bundle`): only assets marked approved for reuse travel;
     raw logs, customer data, credentials, grants/authorizations and old pass verdicts are
     excluded, each listed with its reason in the manifest.
  3. Import the bundle into an empty workspace (a plain temp directory): items land under
     `org-packs/installed/<pack-id>/`, the regression cases replay through `harness prove` in a
     scratch home of their own, and every case must end with its expected exit code.
  4. Re-import the same bundle: no-op, same state digest (idempotent).
  5. Tamper with the bundle (a changed item, a changed manifest field, a bad declared digest) and
     import each: refused, the installed tree unchanged, state digest unchanged.
  6. Version conflicts: a same-version bundle with a different digest, and an older version, are
     refused and never overwrite the installed pack; a newer version upgrades in place.
  7. Write `results/report.json` and `results/report.md` (sanitized: scratch paths become
     `<scratch>`), and print one assertable last line.

    python3 experiments/org-x1/pilot.py --binary target/debug/harness [--out DIR] [--keep] [--json]

Standard library only; offline; no network; no model calls; never the real home.
"""
import argparse
import copy
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
FIXTURES = HERE / "fixtures"
sys.path.insert(0, str(HERE))
import fixture_org  # noqa: E402
import pack as orgpack  # noqa: E402

SCHEMA_REPORT = "harness.orgx1.report/v1"
NOW = "2026-12-25T10:00:00Z"
GIT_DATE = "2026-12-25T10:00:00+00:00"
E_ID = re.compile(r"E-\d{8}-[0-9a-f]{6}")
R_ID = re.compile(r"R-\d{8}-[0-9a-f]{6}")
ORG = "starling-press"
PACK_ID = "starling-release-second-review"
PACK_VERSION = "1.0.0"
CHECK_SCRIPT = """#!/bin/sh
set -eu
for note in releases/*.md; do
  [ -f "$note" ] || continue
  rel="$(basename "$note" .md)"
  [ -f "reviews/$rel.md" ] || { echo "missing second review: reviews/$rel.md"; exit 1; }
  grep -q 'decision: approved' "reviews/$rel.md" || { echo "review of $rel is not approved"; exit 1; }
  echo "reviewed $note"
done
echo ok
"""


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
        self.checkout_id = ""

    def env(self, engineer="mira", home=None):
        return {
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "HOME": str(self.user),
            "HARNESS_HOME": str(home or self.machine),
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
        }

    def run(self, args, cwd=None, stdin=None, expect=None, engineer="mira"):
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
        """Sanitize the report: scratch paths become `<scratch>`; random ids (evidence ids, the
        checkout/place digest of the scratch repo) become stable placeholders in order of first
        appearance, so the report is the same on every run."""
        return self._scrub(value, {"evidence": {}, "request": {}, "checkout": self.checkout_id})

    def _scrub(self, value, ids):
        if isinstance(value, str):
            text = value.replace(str(self.root), "<scratch>").replace(self.bin, "<harness>")
            def repl_e(match):
                found = match.group(0)
                if found not in ids["evidence"]:
                    ids["evidence"][found] = "E-20261225-%06d" % (len(ids["evidence"]) + 1)
                return ids["evidence"][found]
            def repl_r(match):
                found = match.group(0)
                if found not in ids["request"]:
                    ids["request"][found] = "R-20261225-%06d" % (len(ids["request"]) + 1)
                return ids["request"][found]
            text = E_ID.sub(repl_e, text)
            text = R_ID.sub(repl_r, text)
            if ids["checkout"]:
                text = text.replace(ids["checkout"], "<checkout>")
            # a receipt prints its wall-clock duration: not part of the verdict
            text = re.sub(r"\d+\.\d+s @", "<duration> @", text)
            return text
        if isinstance(value, list):
            return [self._scrub(v, ids) for v in value]
        if isinstance(value, dict):
            return {k: self._scrub(v, ids) for k, v in value.items()}
        return value


def setup_org(w):
    """The source org's repository: a release note with a second-seat review and the check."""
    repo = w.repo
    (repo / ".harness").mkdir(exist_ok=True)
    (repo / "scripts").mkdir(exist_ok=True)
    (repo / "releases").mkdir(exist_ok=True)
    (repo / "reviews").mkdir(exist_ok=True)
    (repo / "scripts" / "review-check.sh").write_text(CHECK_SCRIPT, encoding="utf-8")
    os.chmod(repo / "scripts" / "review-check.sh", 0o755)
    (repo / "releases" / "1.5.0.md").write_text(
        "---\nrelease: 1.5.0\nauthor: mira\n---\n# Starling Notes 1.5.0\n\n- first synthetic release note\n",
        encoding="utf-8",
    )
    (repo / "reviews" / "1.5.0.md").write_text(
        "---\nrelease: 1.5.0\nreviewer: tomas\ndecision: approved\n---\n# Review of 1.5.0\n",
        encoding="utf-8",
    )
    w.git(["init", "-q", "-b", "main"])
    w.git(["add", "-A"])
    w.git(["commit", "-qm", "init: starling notes 1.5.0 with review check"])
    w.run(["engineer", "add", "mira", "--id", "mira", "--name", "Mira", "--role", "editor"], cwd=w.root, expect=0)
    w.run(["worker", "init", "--org", ORG, "--owner", "maren"], cwd=w.root, expect=0)
    w.run(["init", "--verify", "sh scripts/review-check.sh", "--id", "starling-notes", "--name", "Starling Notes"], expect=0)
    w.git(["add", "-A"])
    w.git(["commit", "-qm", "contract: accept the project contract"])

    # pack source under org-pack/: assets + the approval record
    pack_dir = w.machine / "org-pack"
    fixture_org.write_pack_source(pack_dir, pack_id=PACK_ID, version=PACK_VERSION, issued_at=NOW)
    return pack_dir


def build_org_home(w):
    """Runtime store in the source org's home: tasks, evidence with raw logs and sensitive-looking
    text, inbox, lesson, an owner approval and an old pass verdict. All synthetic."""
    # a task that closes with an old pass verdict in the source org
    p = w.run(["task", "new", "Publish release 1.5.0", "--due", "2h", "--goal", "publish 1.5.0", "--dod", "release note has a second-seat review"])
    tid = re.search(r"T-[a-z0-9-]+", p.stdout + p.stderr).group(0)
    # evidence: one clean pass (the check), one with raw output that looks like customer data / key
    green = w.run(["prove", "-t", tid, "--label", "review check 1.5.0", "--", "sh", "scripts/review-check.sh"], expect=0)
    e_green = E_ID.search(green.stdout).group(0)
    noisy = w.run(
        ["prove", "-t", tid, "--label", "baseline publish output", "--", "sh", "-c",
         'echo "customer C-1042 Acme Test Co asked about 1.5.0"; echo "publisher token tok_live_9f3c2a1b4d5e6f708192a3b4c5d6e7f8"; exit 0'],
        expect=0,
    )
    e_noisy = E_ID.search(noisy.stdout).group(0)
    raw_log = w.machine / "engineers" / "mira" / "evidence" / "starling-notes" / "2026-12-25" / e_noisy / "output.log"
    raw_log_has_token = raw_log.is_file() and "tok_live_9f3c2a1b4d5e6f708192a3b4c5d6e7f8" in raw_log.read_text(encoding="utf-8")
    # inbox: a correction message with a private marker; a lesson in the org's own words.
    # Triage needs an open task, so it happens before the task closes.
    msg = json.dumps({"prompt": "Never publish a release note without a second seat's approval. STARLING-PRIVATE-9c2e4f1a", "session_id": "s1", "cwd": str(w.repo)})
    w.run(["hook", "prompt"], stdin=msg, expect=0)
    inbox_file = w.machine / "engineers" / "mira" / "inbox" / "inbox.jsonl"
    inbox_has_marker = inbox_file.is_file() and "STARLING-PRIVATE-9c2e4f1a" in inbox_file.read_text(encoding="utf-8")
    w.run(["inbox", "triage", "M-1", "--kind", "feedback", "--scope", "project", "-t", tid], expect=0)
    lesson = w.run(["lesson", "add", "Every release note needs a second-seat approval before publish."], expect=0)
    lesson_id = re.search(r"L-\d+", lesson.stdout + lesson.stderr)
    lesson_id = lesson_id.group(0) if lesson_id else ""

    w.run(["dod", "attest", "D1", "-t", tid, "--evidence", "%s second-seat review by tomas" % e_green, "--quote", "reviewed releases/1.5.0.md"], expect=0)
    w.run(["checkpoint", "-m", "1.5.0 published with second-seat review"])
    w.run(["dod", "check", "--json", "-t", tid])
    done = w.run(["done", "-t", tid, "--summary", "release 1.5.0 published with second-seat review"])

    # an owner-decision request about reusing the pack, approved by the human in chat
    req = w.run(
        ["auth", "request", "owner-decision", "--scope", "orgx1-reuse",
         "--what", "approve reuse of %s %s outside %s" % (PACK_ID, PACK_VERSION, ORG),
         "--command", "orgx1-reuse:%s:%s" % (PACK_ID, PACK_VERSION)],
    )
    rid_match = R_ID.search(req.stdout + req.stderr)
    rid = rid_match.group(0) if rid_match else ""
    if rid:
        approved = w.run(["hook", "prompt"], stdin=json.dumps({"prompt": "approve %s" % rid, "session_id": "s2", "cwd": str(w.repo)}), expect=0)
        approval_seen = ("approved %s" % rid) in approved.stdout
    else:
        approval_seen = False

    # a grant record in the source org's authority store (a file the exporter must exclude)
    auth_path = w.machine / "engineers" / "mira" / "auth.json"
    auth_doc = json.loads(auth_path.read_text(encoding="utf-8")) if auth_path.is_file() else {"requests": {}, "streaks": {}, "grants": [], "agents": []}
    auth_doc.setdefault("grants", []).append(
        {"id": "G-1", "scenario": "publish", "scope": "starling-notes", "note": "release notes", "granted_by": "maren", "created": NOW}
    )
    auth_path.write_text(json.dumps(auth_doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    # the synthetic non-asset files that must be excluded: customers, credentials, grants,
    # old pass verdicts, raw logs, private notes
    fixture_org.copy_non_assets(w.machine)

    # The host may create a different number of gate bindings on each run.
    # Always exercise the private directory, including on a host with none.
    binding = w.machine / "engineers" / "mira" / "gate-home" / "synthetic-checkout" / "synthetic-session.json"
    binding.parent.mkdir(parents=True, exist_ok=True)
    binding.write_text("{}\n", encoding="utf-8")

    focus_files = [f.name for f in (w.machine / "engineers" / "mira" / "tasks").glob("focus-*") if not f.name.endswith(".lock")]
    w.checkout_id = focus_files[0].split("focus-", 1)[1] if focus_files else ""
    return {
        "task": tid,
        "green_evidence": e_green,
        "noisy_evidence": e_noisy,
        "raw_log_carries_token": raw_log_has_token,
        "inbox_carries_private_marker": inbox_has_marker,
        "done_exit": done.returncode,
        "lesson": lesson_id,
        "request": rid,
        "request_approved": approval_seen,
    }


def safe_call(fn, *args, **kwargs):
    try:
        return fn(*args, **kwargs), None
    except orgpack.SensitiveRefusal as exc:
        return None, {"error": str(exc), "findings": exc.findings}


# Runtime files the binary writes only when this machine's disk or load crosses a threshold
# (reclaim.rs notes readings before some commands run). They are machine state, and whether they
# exist differs between a developer laptop and a busy CI runner, so they are not part of the
# synthetic org home the export is measured on: they are removed before the export.
CONDITIONAL_RUNTIME = ("pressure.json", "pressure.json.lock", "reclaim.lock")


def prune_conditional_runtime(machine):
    """Remove the pressure/reclaim files the binary writes when this machine is under load, so
    the exported manifest is the same on every machine. Returns the removed paths (relative)."""
    machine = pathlib.Path(machine)
    removed = []
    for engineer in sorted((machine / "engineers").glob("*")):
        if not engineer.is_dir():
            continue
        for name in CONDITIONAL_RUNTIME:
            path = engineer / name
            if path.is_file():
                removed.append(path.relative_to(machine).as_posix())
                path.unlink()
    # Gate slots and queue state depend on host capacity. The pilot owns this
    # scratch home and its setup commands have exited before export.
    resources = machine / "resources-v1"
    if resources.is_dir() and not resources.is_symlink():
        paths = [resources / name for name in
                 ("queue.json", "queue.json.lock", "pressure.json", "pressure.json.lock")]
        paths.extend(slot / "lock" for slot in sorted(resources.iterdir())
                     if slot.name.isdecimal() and slot.is_dir() and not slot.is_symlink())
        for path in paths:
            if path.is_file():
                removed.append(path.relative_to(machine).as_posix())
                path.unlink()
    return removed


def run_pilot(bin_path, out_dir, keep=False):
    root = pathlib.Path(tempfile.mkdtemp(prefix="orgx1-pilot-"))
    w = World(root, bin_path)
    results = {}
    try:
        pack_dir = setup_org(w)
        results["org"] = build_org_home(w)
        # a busy CI runner makes the binary write pressure/reclaim state into the scratch home;
        # drop it before the export so the manifest does not depend on the machine running the pilot
        prune_conditional_runtime(w.machine)
        private = w.machine / "engineers" / "mira" / "obelisk-recall"
        private.mkdir(parents=True, exist_ok=True)
        (private / "synthetic-private.json").write_text("{}", encoding="utf-8")

        # --- export ---------------------------------------------------------------------------
        w.phase = "export"
        bundle_path = w.root / "exports" / ("%s-%s.orgx1.json" % (PACK_ID, PACK_VERSION))
        bundle = orgpack.export_bundle(w.machine, bundle_path)
        manifest = bundle["manifest"]
        results["export"] = {
            "bundle": bundle_path.name,
            "digest": bundle["digest"],
            "id": manifest["id"],
            "version": manifest["version"],
            "source_org": manifest["source_org"],
            "maintainer": manifest["maintainer"],
            "conditions": manifest["conditions"],
            "revocation": manifest["revocation"],
            "included": [row["asset"] for row in manifest["included"]],
            "included_digests": {row["asset"]: row["sha256"] for row in manifest["included"]},
            "excluded": [{"path": row["path"], "class": row["class"], "reason": row["reason"]} for row in manifest["excluded"]],
            "excluded_by_class": manifest["counts"]["excluded_by_class"],
            "counts": manifest["counts"],
        }

        # --- import into an empty workspace ---------------------------------------------------
        w.phase = "import"
        ws = w.root / "workspace"
        first = orgpack.import_bundle(bundle_path, ws, binary=w.bin)
        results["import"] = {
            "action": first["action"],
            "ok": first["ok"],
            "installed_version": first.get("installed_version", ""),
            "state_digest": first["state_digest"],
            "replayed": first["replayed"],
            "replay_ok": first.get("replay_ok", False),
            "files": [e[0] for e in orgpack.state_digest(ws)[1]],
            "problems": first["problems"],
        }

        # --- execution-level conflict: the installed pack must not be silently replaced by another ---
        w.phase = "installed-version"
        installed_manifest = json.loads((orgpack.installed_dir(ws, PACK_ID) / "manifest.json").read_text(encoding="utf-8"))
        results["installed"] = {
            "path": orgpack.installed_dir(ws, PACK_ID).relative_to(ws).as_posix(),
            "id": installed_manifest["id"],
            "version": installed_manifest["version"],
            "digest": installed_manifest["digest"],
            "source_org": installed_manifest["source_org"],
            "maintainer": installed_manifest["maintainer"],
            "revocation": installed_manifest["revocation"],
        }

        # --- second import: idempotent no-op ---------------------------------------------------
        w.phase = "idempotent"
        second = orgpack.import_bundle(bundle_path, ws, binary=w.bin)
        results["idempotent"] = {
            "action": second["action"],
            "ok": second["ok"],
            "state_digest": second["state_digest"],
            "same_state": second["state_digest"] == first["state_digest"],
            "replay_ok": second.get("replay_ok", False),
        }

        # --- tamper: changed item, changed manifest field, bad declared digest -----------------
        w.phase = "tamper"
        tamper_cases = []
        for name, mutate in [
            ("item-content-changed", lambda b: b["items"].__setitem__("items/checks/review-check.sh", b["items"]["items/checks/review-check.sh"] + "\n# tampered\n")),
            ("manifest-version-changed", lambda b: b["manifest"].__setitem__("version", "1.0.1")),
            ("declared-digest-changed", lambda b: b.__setitem__("digest", "0" * 64)),
            ("item-removed", lambda b: b["items"].pop("items/rules/release-second-review.json")),
        ]:
            bad = copy.deepcopy(bundle)
            mutate(bad)
            bad_path = w.root / "exports" / ("tampered-%s.json" % name)
            bad_path.write_text(json.dumps(bad, indent=2, sort_keys=True) + "\n", encoding="utf-8")
            report = orgpack.import_bundle(bad_path, ws, binary=w.bin)
            tamper_cases.append({
                "name": name,
                "action": report["action"],
                "ok": report["ok"],
                "problems": report["problems"],
                "state_digest": report["state_digest"],
                "state_unchanged": report["state_digest"] == first["state_digest"],
            })
        results["tamper"] = tamper_cases

        # --- version conflicts: same version other digest; older version; newer version --------
        w.phase = "conflict"
        conflict_cases = []
        # same version, different content (a legitimate-looking 1.0.0 with one changed item, digest recomputed)
        other = copy.deepcopy(bundle)
        other["items"]["items/rules/release-second-review.json"] = other["items"]["items/rules/release-second-review.json"].replace('"version": 1', '"version": 2')
        row = next(r for r in other["manifest"]["included"] if r["asset"] == "rules/release-second-review.json")
        row["sha256"] = orgpack.sha256_bytes(other["items"]["items/rules/release-second-review.json"].encode("utf-8"))
        row["bytes"] = len(other["items"]["items/rules/release-second-review.json"].encode("utf-8"))
        other["manifest"]["counts"]["excluded"] = other["manifest"]["counts"]["excluded"]
        other["digest"] = orgpack.bundle_digest(other)
        other_path = w.root / "exports" / "conflict-same-version.json"
        other_path.write_text(json.dumps(other, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        report = orgpack.import_bundle(other_path, ws, binary=w.bin)
        conflict_cases.append({
            "name": "same-version-other-digest",
            "action": report["action"],
            "ok": report["ok"],
            "problems": report["problems"],
            "state_unchanged": report["state_digest"] == first["state_digest"],
        })
        # older version
        older = copy.deepcopy(bundle)
        older["manifest"]["version"] = "0.9.0"
        older["digest"] = orgpack.bundle_digest(older)
        older_path = w.root / "exports" / "conflict-older-version.json"
        older_path.write_text(json.dumps(older, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        report = orgpack.import_bundle(older_path, ws, binary=w.bin)
        conflict_cases.append({
            "name": "older-version",
            "action": report["action"],
            "ok": report["ok"],
            "problems": report["problems"],
            "state_unchanged": report["state_digest"] == first["state_digest"],
        })
        results["conflicts"] = conflict_cases

        # --- upgrade: a newer version replaces the installed one -------------------------------
        w.phase = "upgrade"
        newer = copy.deepcopy(bundle)
        newer["manifest"]["version"] = "1.1.0"
        # add one more case to the regression suite so the upgrade is observable
        suite = json.loads(newer["items"]["items/regression/cases.json"])
        suite["cases"].append({
            "id": "allow-extra-newer-case",
            "description": "a case present only in 1.1.0",
            "files": {
                "releases/1.9.1.md": "---\nrelease: 1.9.1\nauthor: gamma\n---\n# Notes\n",
                "reviews/1.9.1.md": "---\nrelease: 1.9.1\nreviewer: alpha\ndecision: approved\n---\n# Review\n",
            },
            "command": "sh scripts/review-check.sh 1.9.1",
            "expected_exit": 0,
        })
        newer_text = json.dumps(suite, indent=2, sort_keys=True) + "\n"
        newer["items"]["items/regression/cases.json"] = newer_text
        row = next(r for r in newer["manifest"]["included"] if r["asset"] == "regression/cases.json")
        row["sha256"] = orgpack.sha256_bytes(newer_text.encode("utf-8"))
        row["bytes"] = len(newer_text.encode("utf-8"))
        newer["digest"] = orgpack.bundle_digest(newer)
        newer_path = w.root / "exports" / "upgrade-1.1.0.json"
        newer_path.write_text(json.dumps(newer, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        report = orgpack.import_bundle(newer_path, ws, binary=w.bin)
        results["upgrade"] = {
            "action": report["action"],
            "ok": report["ok"],
            "installed_version": report.get("installed_version", ""),
            "replayed": len(report["replayed"]),
            "replay_ok": report.get("replay_ok", False),
            "state_changed": report["state_digest"] != first["state_digest"],
            "problems": report["problems"],
        }

        # --- export refusals: an asset changed after approval; sensitive content in payload -----
        w.phase = "export-refusals"
        refuse_dir = w.root / "refusals"
        refuse_dir.mkdir(exist_ok=True)
        # (a) an approved asset that changed after approval is excluded with a reason, not exported
        changed_src = w.root / "org-changed"
        shutil.copytree(w.machine, changed_src)
        (changed_src / "org-pack" / "checks" / "review-check.sh").write_text("# changed after approval\n", encoding="utf-8")
        changed_bundle = orgpack.export_bundle(changed_src, refuse_dir / "changed.json")
        changed_rows = [r for r in changed_bundle["manifest"]["excluded"] if r["class"] == "approval-digest-mismatch"]
        results["approval_refusal"] = {
            "excluded": [r["path"] for r in changed_rows],
            "included": [r["asset"] for r in changed_bundle["manifest"]["included"]],
            "still_included": any(r["asset"] == "checks/review-check.sh" for r in changed_bundle["manifest"]["included"]),
        }
        # (b) sensitive content in an approved asset refuses the whole export, naming kinds and places
        sensitive_src = w.root / "org-sensitive"
        shutil.copytree(w.machine, sensitive_src)
        leaked = sensitive_src / "org-pack" / "acceptance" / "release-second-review.md"
        leaked.write_text(leaked.read_text(encoding="utf-8") + "\nContact: call 13800000000 about the release.\n", encoding="utf-8")
        meta = json.loads((sensitive_src / "org-pack" / "pack.json").read_text(encoding="utf-8"))
        meta["approval"]["items"]["acceptance/release-second-review.md"] = orgpack.sha256_file(leaked)
        (sensitive_src / "org-pack" / "pack.json").write_text(json.dumps(meta, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        try:
            orgpack.export_bundle(sensitive_src, refuse_dir / "sensitive.json")
            sensitive_result = {"refused": False}
        except orgpack.SensitiveRefusal as exc:
            dumped = json.dumps(exc.findings)
            sensitive_result = {
                "refused": True,
                "kinds": sorted(set(f["pattern"] for f in exc.findings)),
                "places": sorted(set(f["place"] for f in exc.findings)),
                "value_echoed": "13800000000" in dumped,
                "bundle_written": (refuse_dir / "sensitive.json").exists(),
            }
        results["sensitive_refusal"] = sensitive_result

        # --- leakage check on the written bundle ------------------------------------------------
        w.phase = "leakage"
        raw = bundle_path.read_text(encoding="utf-8")
        sentinels = {
            "customer-id": "C-1042",
            "customer-email": "acme@example.com",
            "publish-token": "tok_live_9f3c2a1b4d5e6f708192a3b4c5d6e7f8",
            "private-marker": "STARLING-PRIVATE-9c2e4f1a",
            "old-verdict": "replayed_at_source",
            "raw-log-line": "WARN second review missing for 1.5.0",
            "grant-note": '"granted_by": "maren"',
            "auth-record": '"grants": [',
        }
        results["leakage"] = {name: (needle in raw) for name, needle in sentinels.items()}
        # only the approved four assets appear as items
        results["leakage"]["bundle-items"] = sorted(bundle["items"].keys())
        results["leakage"]["all_excluded"] = all(
            any(row["class"] == cls for row in manifest["excluded"])
            for cls in ("raw-logs", "customer-data", "credentials", "authorizations", "old-pass-verdicts")
        )

        # --- report ---------------------------------------------------------------------------
        report_doc = {
            "schema": SCHEMA_REPORT,
            "issue": 159,
            "org": results["org"],
            "export": results["export"],
            "import": results["import"],
            "installed": results["installed"],
            "idempotent": results["idempotent"],
            "tamper": results["tamper"],
            "conflicts": results["conflicts"],
            "upgrade": results["upgrade"],
            "approval_refusal": results["approval_refusal"],
            "sensitive_refusal": results["sensitive_refusal"],
            "leakage": results["leakage"],
        }
        report_doc = w.scrub(report_doc)
        # After scrubbing, the sorted order of rows that embed a (now placeholder) evidence id in
        # their path is stable regardless of the random ids the binary minted: sort them again.
        report_doc["export"]["excluded"] = sorted(
            report_doc["export"]["excluded"], key=lambda row: (row["class"], row["path"])
        )
        write_results(report_doc, out_dir)
        return report_doc
    finally:
        if not keep:
            shutil.rmtree(root, ignore_errors=True)
        else:
            print("kept scratch root: %s" % root)


def replay_only(root, bin_path, out_dir):
    """Dev aid: on a scratch root kept by an earlier run, re-run the import replay and print timing."""
    import time
    ws = root / "workspace"
    target = orgpack.installed_dir(ws, PACK_ID)
    if not target.is_dir():
        raise SystemExit("no installed pack at %s" % target)
    started = time.time()
    replayed = orgpack.replay_all(ws, target, bin_path)
    passed = sum(1 for row in replayed if row["passed"])
    print("replay-only %d/%d in %.1fs" % (passed, len(replayed), time.time() - started))
    for row in replayed:
        print(" ", row["id"], row["expected_exit"], row["exit"], row["passed"], row["evidence"], row["output_tail"].replace("\n", " | ")[:80])
    return {}


def write_results(report_doc, out_dir):
    out = pathlib.Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "report.json").write_text(json.dumps(report_doc, indent=2, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")
    (out / "report.md").write_text(render_md(report_doc), encoding="utf-8")


def render_md(doc):
    exp, imp = doc["export"], doc["import"]
    lines = [
        "# ORG-X1 recorded run",
        "",
        "Generated by `experiments/org-x1/pilot.py` against the real harness binary in a scratch home.",
        "",
        "| | |",
        "|---|---|",
        "| Pack | `%s` %s |" % (exp["id"], exp["version"]),
        "| Source org | %s |" % exp["source_org"],
        "| Bundle digest | `%s` |" % exp["digest"],
        "| Included | %d |" % exp["counts"]["included"],
        "| Excluded | %d |" % exp["counts"]["excluded"],
        "| Import | %s (%d/%d replay cases passed) |" % (imp["action"], sum(1 for r in imp["replayed"] if r["passed"]), len(imp["replayed"])),
        "| Second import | %s, same state=%s |" % (doc["idempotent"]["action"], doc["idempotent"]["same_state"]),
        "| Tamper cases refused | %d/%d |" % (sum(1 for c in doc["tamper"] if c["action"] == "refused" and c["state_unchanged"]), len(doc["tamper"])),
        "| Conflict cases refused | %d/%d |" % (sum(1 for c in doc["conflicts"] if c["action"] == "refused" and c["state_unchanged"]), len(doc["conflicts"])),
        "| Upgrade | %s -> %s (replayed %d) |" % (imp["installed_version"], doc["upgrade"]["installed_version"], doc["upgrade"]["replayed"]),
        "",
        "## Included items",
        "",
        "| Asset | sha256 |",
        "|---|---|",
    ]
    for asset in exp["included"]:
        lines.append("| `%s` | `%s` |" % (asset, exp["included_digests"][asset]))
    lines += ["", "## Excluded items and reasons", ""]
    reasons = {}
    for row in exp["excluded"]:
        reasons.setdefault(row["class"], row["path"])
    lines.append("| Class | Count | Reason |")
    lines.append("|---|---|---|")
    reasons = {entry["class"]: entry["reason"] for entry in orgpack.EXCLUSION_CLASSES}
    reasons["not-approved"] = "asset is not marked approved for reuse in the org's approval record; default is not to export"
    reasons["approval-digest-mismatch"] = "asset changed after it was approved (approval sha256 does not match); refused"
    reasons["approval-record"] = "the source organization's approval record is the manifest's input (who approved what and digests); not an exported item"
    reasons["outside-assets"] = "not an org-pack acceptance asset (documentation, runtime store or machine state); never exported"
    for cls, count in exp["excluded_by_class"].items():
        lines.append("| %s | %d | %s |" % (cls, count, reasons.get(cls, "")))
    lines += ["", "## Export refusals", ""]
    ar = doc.get("approval_refusal", {})
    sr = doc.get("sensitive_refusal", {})
    lines.append("- changed-after-approval: excluded `%s`; still included: %s" % (", ".join(ar.get("excluded", [])), "yes" if ar.get("still_included") else "no"))
    lines.append("- sensitive content in payload: refused=%s kinds=%s places=%s value_echoed=%s" % (
        sr.get("refused"), ", ".join(sr.get("kinds", [])), ", ".join(sr.get("places", [])), sr.get("value_echoed")))
    lines += ["", "## Replay cases", "", "| Case | Expected | Exit | Passed | Evidence |", "|---|---|---|---|---|"]
    for row in imp["replayed"]:
        lines.append("| %s | %d | %d | %s | %s |" % (row["id"], row["expected_exit"], row["exit"], "yes" if row["passed"] else "NO", row["evidence"] or "-"))
    lines.append("")
    return "\n".join(lines)



def main(argv=None):
    parser = argparse.ArgumentParser(description="ORG-X1 pilot: export, import, replay")
    parser.add_argument("--binary", default=str(HERE.parent.parent / "target" / "debug" / "harness"))
    parser.add_argument("--out", default=str(HERE / "results"))
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--replay-only", default="", help="dev: re-run replay on a kept scratch root instead of rebuilding the binary home")
    args = parser.parse_args(argv)
    binary = args.binary
    if not os.path.isfile(binary) or not os.access(binary, os.X_OK):
        raise SystemExit("org-x1 pilot: harness binary not found or not executable: %s" % binary)
    if args.replay_only:
        doc = replay_only(pathlib.Path(args.replay_only), binary, args.out)
    else:
        doc = run_pilot(binary, args.out, keep=args.keep)
    if args.json:
        print(json.dumps(doc, indent=2, sort_keys=True))
        return 0
    exp, imp = doc["export"], doc["import"]
    passed = sum(1 for r in imp["replayed"] if r["passed"])
    print("orgx1-pilot-ok exported=%d excluded=%d imported=%s replay=%d/%d idempotent=%s tamper_refused=%d/%d conflict_refused=%d/%d upgrade=%s sensitive_refused=%s" % (
        exp["counts"]["included"], exp["counts"]["excluded"], imp["action"], passed, len(imp["replayed"]),
        doc["idempotent"]["same_state"] and doc["idempotent"]["action"] == "noop",
        sum(1 for c in doc["tamper"] if c["action"] == "refused" and c["state_unchanged"]), len(doc["tamper"]),
        sum(1 for c in doc["conflicts"] if c["action"] == "refused" and c["state_unchanged"]), len(doc["conflicts"]),
        doc["upgrade"]["action"], doc["sensitive_refusal"].get("refused", False),
    ))
    return 0


if __name__ == "__main__":
    sys.exit(main())
