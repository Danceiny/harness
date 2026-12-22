#!/usr/bin/env python3
"""Sharing rules for the RSI-012 shared method pool (issue #32).

Only an owner-approved abstract hypothesis and synthetic tests may enter a shared candidate, and
nothing is exported by default. A candidate directory passes the gate only when:

  1. owner approval: `approval.json` is present, says `approved: true`, names the approver and
     the harness `owner-decision` request, and lists the approved content files with their sha256;
     when a harness binary is given, that request must be approved or used in the engineer's auth
     ledger (`harness auth show <R-id>` exit 0) - pending, denied or missing fails;
  2. nothing unapproved travels: every content file in the directory is one of the approved items
     with a matching sha256, and every approved item exists;
  3. no organization content leaks: no organization, seat, product, path, rule name, correction
     marker or evidence/message/lesson id from either pilot organization appears in any file;
  4. the independent verifier accepted it: the `harness rsi reverify` report names this candidate,
     its verdict is `accept`, no counterexample screen hit, and its diff_sha256 equals the one the
     owner approved.

A shared candidate can be withdrawn (`withdraw`): the pool marks it withdrawn and a further export
needs a fresh owner approval (a new request id). Standard library only, Python 3.9+.

    python3 experiments/rsi-012/share_gate.py check <candidate-dir> [--harness BIN] [--verifier-report PATH]
    python3 experiments/rsi-012/share_gate.py export <candidate-dir> --pool DIR --verifier-report PATH --harness BIN
    python3 experiments/rsi-012/share_gate.py withdraw <pool-dir> --candidate ID --by WHO --reason WHY
"""
import argparse
import hashlib
import json
import pathlib
import re
import shutil
import subprocess
import sys

SCHEMA_POOL = "harness.rsi012.pool/v1"
SCHEMA_APPROVAL = "harness.rsi012.share-approval/v1"

# Everything that belongs to one of the two pilot organizations and must never travel with a
# shared method candidate. Matched case-insensitively except the sentinel and the id shapes.
ORG_MARKERS = [
    r"(?i)helioscope",
    r"(?i)bramble",
    r"(?i)field notes",
    r"(?i)hollow notes",
    r"(?i)release-second-review",
    r"(?i)review-gate",
    r"(?i)publish-authority",
    r"(?i)field-notes-delivery",
    r"(?i)hollow-notes-delivery",
    r"(?i)editorial-record",
    r"(?i)release-review",
    r"HELIOSCOPE-A-ONLY",
    r"(?i)\btomas-reviewer\b",
    r"(?i)\bmira\b",
    r"(?i)\bines\b",
    r"(?i)\bbo\b",
    r"(?i)releases/",
    r"(?i)reviews/",
    r"\bE-\d{8}-[0-9a-f]{6}\b",
    r"\bR-\d{8}-[0-9a-f]{6}\b",
    r"\bM-\d+\b",
    r"\bL-\d+\b",
    r"(?i)\bcand_org03_",
]
ID_SHAPES = [r"\bE-\d{8}-[0-9a-f]{6}\b", r"\bR-\d{8}-[0-9a-f]{6}\b", r"\bM-\d+\b", r"\bL-\d+\b"]


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def leak_hits(text):
    """The organization markers found in `text` (empty: clean)."""
    hits = []
    for pattern in ORG_MARKERS:
        for found in re.finditer(pattern, text):
            hits.append("%s: %s" % (pattern, found.group(0)))
    return sorted(set(hits))


def load_approval(candidate_dir):
    path = pathlib.Path(candidate_dir) / "approval.json"
    if not path.is_file():
        return None, "approval.json: missing (an unapproved candidate is never shared)"
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as exc:
        return None, "approval.json: not JSON (%s)" % exc
    return doc, None


def approval_problems(doc, candidate_dir):
    problems = []
    if not isinstance(doc, dict):
        return ["approval.json: must be a JSON object"]
    if doc.get("schema") != SCHEMA_APPROVAL:
        problems.append("approval.json: schema must be %r" % SCHEMA_APPROVAL)
    if doc.get("approved") is not True:
        problems.append("approval.json: approved is not true (default is NOT to export)")
    if not isinstance(doc.get("approved_by"), str) or not doc["approved_by"].strip():
        problems.append("approval.json: approved_by (who approved) is missing")
    if not isinstance(doc.get("approved_at"), str) or not doc["approved_at"].strip():
        problems.append("approval.json: approved_at is missing")
    request = doc.get("request", "")
    if not isinstance(request, str) or not request.strip():
        problems.append("approval.json: request (the harness owner-decision request id) is missing")
    items = doc.get("items")
    if not isinstance(items, dict) or not items:
        problems.append("approval.json: items (approved file -> sha256) is missing or empty")
        return problems
    root = pathlib.Path(candidate_dir)
    for name, digest in sorted(items.items()):
        path = root / name
        if not path.is_file():
            problems.append("approved item %s is missing from the candidate" % name)
        elif sha256(path) != digest:
            problems.append("approved item %s has changed since approval (sha256 mismatch)" % name)
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        if rel in ("approval.json", "manifest.json"):
            continue
        if rel not in items:
            problems.append("%s is not an owner-approved item" % rel)
    return problems


def items_digest(items):
    """The digest of the approved items (name -> sha256), independent of JSON formatting."""
    canonical = json.dumps(items, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(canonical).hexdigest()


def share_command(items):
    """The command string the owner's owner-decision request is filed for: binds the approval to
    exactly these approved items."""
    return "rsi012-share:" + items_digest(items)


def request_problems(request_id, harness, items, env=None):
    """Ask the harness whether the owner-decision request was approved (or already used) for
    exactly these approved items."""
    proc = subprocess.run(
        [harness, "auth", "show", request_id],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        universal_newlines=True,
        env=env,
    )
    text = (proc.stdout + proc.stderr).strip()
    if proc.returncode != 0:
        return ["owner-decision request %s is not approved (auth show exit %d: %s)" % (request_id, proc.returncode, text[:160])]
    lines = text.splitlines()
    first = lines[0] if lines else ""
    if "[approved]" not in first and "[used]" not in first:
        return ["owner-decision request %s is not approved (%s)" % (request_id, first[:160])]
    if not isinstance(items, dict) or not items:
        return ["approval.json: items missing; the request cannot be bound to content"]
    expected = share_command(items)
    command = ""
    for line in lines:
        if line.startswith("Command: "):
            command = line[len("Command: "):].strip()
            break
    if command != expected:
        return ["owner-decision request %s was filed for %r, not for the approved items (%r)" % (request_id, command, expected)]
    return []


def verifier_problems(report_path, candidate_id, diff_sha256):
    if not report_path:
        return ["no verifier report given: an independent `harness rsi reverify` accept is required"]
    path = pathlib.Path(report_path)
    if not path.is_file():
        return ["verifier report %s is missing" % report_path]
    try:
        report = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as exc:
        return ["verifier report is not JSON (%s)" % exc]
    problems = []
    if report.get("candidate") != candidate_id:
        problems.append("verifier report is for %r, not %r" % (report.get("candidate"), candidate_id))
    verdict = report.get("verdict", {})
    if verdict.get("decision") != "accept":
        problems.append("verifier verdict is %r, not 'accept'" % verdict.get("decision"))
    for screen in report.get("screens", []):
        if screen.get("status") != "pass":
            problems.append("verifier screen %s hit: %s" % (screen.get("id"), screen.get("detail", "")))
    if diff_sha256 and report.get("diff_sha256") != diff_sha256:
        problems.append("verifier report diff_sha256 %r does not match the approved manifest diff_sha256 %r" % (report.get("diff_sha256"), diff_sha256))
    return problems


def candidate_problems(candidate_dir, harness=None, verifier_report=None, env=None):
    """Every reason the candidate must not be shared (empty: it may be)."""
    root = pathlib.Path(candidate_dir)
    problems = []
    if not root.is_dir():
        return ["candidate directory %s does not exist" % candidate_dir]
    doc, error = load_approval(root)
    if error:
        return [error]
    problems.extend(approval_problems(doc, root))
    # Content leak scan over every content file in the candidate directory. approval.json and
    # manifest.json are metadata (bound by hashes); they carry request/evidence ids by nature.
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        if rel in ("approval.json", "manifest.json"):
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            problems.append("%s: not readable UTF-8 text" % rel)
            continue
        for hit in leak_hits(text):
            problems.append("%s: organization content leak (%s)" % (rel, hit))
    if harness:
        request = doc.get("request", "") if isinstance(doc, dict) else ""
        if request:
            problems.extend(request_problems(request, harness, doc.get("items"), env=env))
    manifest_path = root / "manifest.json"
    diff_sha256 = ""
    if manifest_path.is_file():
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            diff_sha256 = manifest.get("source", {}).get("diff_sha256", "")
        except ValueError:
            problems.append("manifest.json: not JSON")
    else:
        problems.append("manifest.json: missing (the candidate is not bound to a base and diff)")
    if verifier_report is not None:
        candidate_id = ""
        if manifest_path.is_file():
            try:
                candidate_id = json.loads(manifest_path.read_text(encoding="utf-8")).get("id", "")
            except ValueError:
                candidate_id = ""
        problems.extend(verifier_problems(verifier_report, candidate_id, diff_sha256))
    return problems


def pool_path(pool_dir):
    return pathlib.Path(pool_dir) / "pool.json"


def load_pool(pool_dir):
    path = pool_path(pool_dir)
    if not path.is_file():
        return {"schema": SCHEMA_POOL, "candidates": {}}
    return json.loads(path.read_text(encoding="utf-8"))


def save_pool(pool_dir, pool):
    path = pool_path(pool_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(pool, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def export(candidate_dir, pool_dir, verifier_report, harness, env=None):
    root = pathlib.Path(candidate_dir)
    problems = candidate_problems(root, harness=harness, verifier_report=verifier_report, env=env)
    if problems:
        return problems, None
    manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    approval = json.loads((root / "approval.json").read_text(encoding="utf-8"))
    pool = load_pool(pool_dir)
    existing = pool["candidates"].get(manifest["id"])
    if existing and existing.get("state") == "shared" and existing.get("request") == approval["request"]:
        return [], existing  # idempotent: the same approved candidate is already shared
    if existing and existing.get("state") == "withdrawn":
        # A withdrawn candidate comes back only under a fresh owner approval (a different request).
        if existing.get("request") == approval["request"]:
            return ["%s was withdrawn under request %s; a fresh owner approval (a new request) is required" % (manifest["id"], approval["request"])], None
    target = pathlib.Path(pool_dir) / "candidates" / manifest["id"]
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    files = []
    for name in sorted(approval["items"]):
        src = root / name
        dst = target / name
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
        files.append({"name": name, "sha256": sha256(dst)})
    shutil.copy2(root / "manifest.json", target / "manifest.json")
    shutil.copy2(root / "approval.json", target / "approval.json")
    entry = {
        "id": manifest["id"],
        "state": "shared",
        "request": approval["request"],
        "approved_by": approval["approved_by"],
        "approved_at": approval["approved_at"],
        "diff_sha256": manifest["source"]["diff_sha256"],
        "candidate_sha": manifest["source"]["candidate_sha"],
        "base_sha": manifest["source"]["base_sha"],
        "files": files,
        "verifier_decision": "accept",
        "history": (existing or {}).get("history", []) + [{"event": "shared", "request": approval["request"], "at": approval["approved_at"]}],
    }
    pool["candidates"][manifest["id"]] = entry
    save_pool(pool_dir, pool)
    return [], entry


def withdraw(pool_dir, candidate_id, by, reason, at):
    pool = load_pool(pool_dir)
    entry = pool["candidates"].get(candidate_id)
    if not entry:
        return ["no shared candidate %r in the pool" % candidate_id], None
    if entry.get("state") == "withdrawn":
        return [], entry
    entry["state"] = "withdrawn"
    entry["withdrawn_by"] = by
    entry["withdrawn_reason"] = reason
    entry["withdrawn_at"] = at
    entry["history"].append({"event": "withdrawn", "by": by, "reason": reason, "at": at})
    save_pool(pool_dir, pool)
    return [], entry


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command")
    check = sub.add_parser("check")
    check.add_argument("candidate_dir")
    check.add_argument("--harness", default="")
    check.add_argument("--verifier-report", default="")
    exp = sub.add_parser("export")
    exp.add_argument("candidate_dir")
    exp.add_argument("--pool", required=True)
    exp.add_argument("--verifier-report", required=True)
    exp.add_argument("--harness", required=True)
    exp.add_argument("--json", action="store_true")
    wd = sub.add_parser("withdraw")
    wd.add_argument("pool_dir")
    wd.add_argument("--candidate", required=True)
    wd.add_argument("--by", required=True)
    wd.add_argument("--reason", required=True)
    wd.add_argument("--at", default="2026-12-22T10:00:00Z")
    wd.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if args.command == "check":
        problems = candidate_problems(args.candidate_dir, harness=args.harness or None,
                                      verifier_report=args.verifier_report or None)
        for problem in problems:
            print("refused: %s" % problem)
        if not problems:
            print("share-gate-ok: owner-approved abstract hypothesis and synthetic tests only")
        return 0 if not problems else 1
    if args.command == "export":
        problems, entry = export(args.candidate_dir, args.pool, args.verifier_report, args.harness)
        for problem in problems:
            print("refused: %s" % problem)
        if problems:
            return 1
        if args.json:
            print(json.dumps(entry, indent=2, sort_keys=True))
        else:
            print("exported %s (request %s, %d files) to %s" % (entry["id"], entry["request"], len(entry["files"]), args.pool))
        return 0
    if args.command == "withdraw":
        problems, entry = withdraw(args.pool, args.candidate, args.by, args.reason, args.at)
        for problem in problems:
            print("refused: %s" % problem)
        if problems:
            return 1
        if args.json:
            print(json.dumps(entry, indent=2, sort_keys=True))
        else:
            print("withdrew %s (%s): %s" % (entry["id"], entry["state"], args.reason))
        return 0
    parser.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
