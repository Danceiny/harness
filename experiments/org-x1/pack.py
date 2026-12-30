#!/usr/bin/env python3
"""ORG-X1 (#159): export an organization's approved acceptance assets as a versioned Org Pack
bundle, import it into an empty workspace, and replay its regression cases.

The model:
  * an organization home (a synthetic HARNESS_HOME, never the real one) holds the usual harness
    store: engineers, tasks, evidence, inbox, lessons, auth requests, contract records — plus the
    organization's own pack source under `org-pack/`: acceptance contracts, rules, checks and
    regression cases, and an approval record that marks each asset approved for reuse by digest.
  * only assets marked approved for reuse are exported. Everything else in the home is excluded by
    class, each exclusion listed with its reason: raw logs, customer data, credentials,
    grants/authorizations and old pass verdicts (plus the receiver's own rule: an unapproved asset
    or a private store file never travels).
  * the bundle is one JSON file with a manifest: identity and provenance (id, version, source org,
    conditions, maintainer, revocation method), included items with sha256 digests, excluded items
    with reasons, and a sha256 digest over the manifest and the ordered item digests.
  * importing into an empty workspace checks the bundle digest, refuses tampered bundles, refuses
    to overwrite a different already-installed version (same version with another digest, or an
    older version), and is idempotent: a second import of the same bundle is a no-op and leaves
    the same state digest.
  * the imported regression cases are replayed in the workspace with the real harness binary
    (`harness prove`) and the verdicts must match the bundle's expected outcomes.

Standard library only, Python 3.9+. Never touches the real ~/.harness.

    python3 experiments/org-x1/pack.py export --org-home DIR --out FILE
    python3 experiments/org-x1/pack.py import FILE --workspace DIR [--binary BIN] [--report FILE]
    python3 experiments/org-x1/pack.py state --workspace DIR
"""
import argparse
import fnmatch
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sensitive  # noqa: E402

SCHEMA_BUNDLE = "harness.orgx1.pack/v1"
SCHEMA_MANIFEST = "harness.orgx1.manifest/v1"
SCHEMA_STATE = "harness.orgx1.state/v1"
SCHEMA_SUITE = "harness.orgx1.regression-suite/v1"
DEFAULT_INSTALL_DIR = Path("org-packs") / "installed"
# How long a replayed case may take before it counts as hung. Not how fast it is: on a busy machine a sound one
# waited two minutes for its programs to start.
HANG_SECONDS = 1800
DURATION = re.compile(r"\d+\.\d+s @")

# The exclusion classes an org export applies by default, in match order. `patterns` match the
# org-home-relative path; `reason` is the sentence written into the manifest for every file of the
# class.
EXCLUSION_CLASSES = [
    {
        "class": "runtime",
        "reason": "runtime locks, pressure and machine roster files are machine state; never exported",
        "patterns": ["**/*.lock", "**/pressure.json", "machine.toml"],
    },
    {
        "class": "credentials",
        "reason": "credentials, keys and secret stores must never leave the source organization",
        "patterns": ["credentials/**", "secrets/**", "**/*secret*", "**/*.pem", "**/*.key", "**/*token*"],
    },
    {
        "class": "authorizations",
        "reason": "grants, approval requests and authority files are the source organization's authority record; a receiving organization decides its own",
        "patterns": ["**/auth.json", "auth*.json", "authorizations/**", "grants/**", "**/policy.toml", "**/engineer.toml", "**/worker.json"],
    },
    {
        "class": "customer-data",
        "reason": "customer records and customer identifiers are not reusable acceptance assets",
        "patterns": ["customers/**", "data/customers/**", "**/*customer*"],
    },
    {
        "class": "raw-logs",
        "reason": "raw command output, journals, sessions, inbox text and evidence logs stay in the source organization; export carries references, not logs",
        "patterns": ["**/output.log", "**/*.log", "**/journal/**", "**/sessions/**", "**/inbox/**", "**/evidence/**", "**/index.jsonl", "**/seals.jsonl"],
    },
    {
        "class": "old-pass-verdicts",
        "reason": "old pass verdicts, task records and accepted-contract caches are not proof for the receiver; the receiver replays the regression cases itself",
        "patterns": ["results/**", "verdicts/**", "**/projects/**", "**/contracts/**", "**/tasks/**", "**/dod-last.json", "**/dod-cache.json", "**/gates.json"],
    },
]

ASSET_DIRS = ("acceptance", "rules", "checks", "regression")
KIND_BY_DIR = {
    "acceptance": "acceptance-contract",
    "rules": "rule",
    "checks": "check",
    "regression": "regression-case",
}


class SensitiveRefusal(Exception):
    """The payload would carry sensitive content; the export refuses and names kinds and places."""

    def __init__(self, findings):
        self.findings = findings
        patterns = sorted(set(f["pattern"] for f in findings))
        super().__init__("sensitive content found in export payload: %s" % ", ".join(patterns))


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return sha256_bytes(Path(path).read_bytes())


def canonical(doc):
    """Canonical JSON text used for every digest: sorted keys, no whitespace."""
    return json.dumps(doc, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def rel_posix(path, root):
    return Path(path).resolve().relative_to(Path(root).resolve()).as_posix()


def match_any(rel, patterns):
    for pattern in patterns:
        if fnmatch.fnmatchcase(rel, pattern):
            return pattern
        if pattern.startswith("**/") and fnmatch.fnmatchcase(rel, pattern[3:]):
            return pattern
    return None


def exclusion_for(rel):
    for entry in EXCLUSION_CLASSES:
        hit = match_any(rel, entry["patterns"])
        if hit:
            return entry["class"], entry["reason"], hit
    return None


def count_by_class(rows):
    out = {}
    for row in rows:
        out[row["class"]] = out.get(row["class"], 0) + 1
    return dict(sorted(out.items()))


def load_pack_source(org_home):
    """The organization's pack source: `<org_home>/org-pack/pack.json` plus asset directories."""
    org_home = Path(org_home)
    src = org_home / "org-pack"
    meta_path = src / "pack.json"
    if not meta_path.is_file():
        raise SystemExit("org-x1: no pack source at %s (expected org-pack/pack.json)" % src)
    meta = json.loads(meta_path.read_text(encoding="utf-8"))
    return src, meta


def build_manifest(org_home, pack_src, meta):
    """Walk the org home and the pack source; produce the manifest.

    Returns (manifest, payload_items). `payload_items` maps bundle-relative path -> bytes.
    """
    org_home = Path(org_home)
    pack_src = Path(pack_src)
    approval = meta.get("approval", {})
    approved = approval.get("items", {})
    included = []
    excluded = []
    payload = {}
    seen_paths = set()

    # 1. The pack source: approved assets travel; unapproved or changed-since-approval assets do not.
    for sub in ASSET_DIRS:
        base = pack_src / sub
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if not path.is_file():
                continue
            rel_pack = rel_posix(path, pack_src)
            rel_home = rel_posix(path, org_home)
            seen_paths.add(rel_home)
            data = path.read_bytes()
            digest = sha256_bytes(data)
            if rel_pack not in approved:
                excluded.append({
                    "path": rel_home,
                    "class": "not-approved",
                    "reason": "asset is not marked approved for reuse in the org's approval record; default is not to export",
                })
                continue
            if approved[rel_pack] != digest:
                excluded.append({
                    "path": rel_home,
                    "class": "approval-digest-mismatch",
                    "reason": "asset changed after it was approved (approval sha256 does not match); refused",
                })
                continue
            manifest_rel = "items/" + rel_pack
            included.append({
                "path": manifest_rel,
                "asset": rel_pack,
                "kind": KIND_BY_DIR[sub],
                "sha256": digest,
                "bytes": len(data),
                "approved": True,
            })
            payload[manifest_rel] = data

    # 2. Keep the private archive opaque. Even a filename inside it can
    # identify a checkout, author or message. Do not traverse it or include
    # a record count in the transferable exclusion report.
    outside = []
    for current, dirs, files in os.walk(org_home):
        parent = Path(current)
        parts = parent.relative_to(org_home).parts
        if len(parts) == 2 and parts[0] == "engineers":
            for name, category, reason in (
                ("distillation", "raw-logs", "private question archives, delivery queues and keys stay local"),
                ("obelisk-recall", "raw-logs", "approved excerpts and repository scope stay local"),
                ("gate-home", "runtime", "local checkout and session bindings stay local"),
            ):
                if name in dirs:
                    dirs.remove(name)
                    excluded.append({
                        "path": rel_posix(parent / name, org_home) + "/",
                        "class": category,
                        "reason": reason,
                    })
        outside.extend(parent / name for name in files)
    for path in sorted(outside):
        if not path.is_file():
            continue
        rel = rel_posix(path, org_home)
        if rel in seen_paths:
            continue
        if rel == "org-pack/pack.json":
            # the approval record and identity are the manifest's input, not an exported item
            continue
        hit = exclusion_for(rel)
        if hit is not None:
            cls, reason, pattern = hit
            excluded.append({"path": rel, "class": cls, "reason": reason, "matched": pattern})
        elif rel == "org-pack/approval.json":
            excluded.append({
                "path": rel,
                "class": "approval-record",
                "reason": "the source organization's approval record is the manifest's input (who approved what and digests); not an exported item",
            })
        elif rel.startswith("org-pack/"):
            excluded.append({
                "path": rel,
                "class": "not-approved",
                "reason": "org-pack file not listed in the approved reuse record; default is not to export",
            })
        else:
            excluded.append({
                "path": rel,
                "class": "outside-assets",
                "reason": "not an org-pack acceptance asset (documentation, runtime store or machine state); never exported",
            })

    # 3. Sensitive-content scan of everything that would travel; a finding refuses the export.
    findings = []
    for rel, data in sorted(payload.items()):
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            findings.append({"id": "S-binary", "pattern": "binary", "label": "non-text item", "place": rel})
            continue
        sensitive.scan_text(rel, text, findings)
    if findings:
        raise SensitiveRefusal(findings)

    manifest = {
        "schema": SCHEMA_MANIFEST,
        "id": meta["id"],
        "version": meta["version"],
        "source_org": meta["source_org"],
        "conditions": meta["conditions"],
        "maintainer": meta["maintainer"],
        "revocation": meta["revocation"],
        "approved_by": approval.get("approved_by", ""),
        "approved_at": approval.get("approved_at", ""),
        "issued_at": meta.get("issued_at", ""),
        "included": sorted(included, key=lambda row: row["path"]),
        "excluded": sorted(excluded, key=lambda row: (row["class"], row["path"])),
        "counts": {
            "included": len(included),
            "excluded": len(excluded),
            "excluded_by_class": count_by_class(excluded),
        },
        "sensitive_scan": {"findings": 0, "note": "payload scanned with the #235 pattern set; a finding refuses the export"},
    }
    return manifest, payload


def bundle_digest(bundle):
    """The digest over identity, provenance and the ordered item digests: the tamper check.

    It covers what the receiver installs and trusts: schema, every manifest field that states what
    the pack is and where it comes from, and the sha256 of every carried item. The exclusion list
    and the counts are documentation of what stayed behind; changing them changes nothing that is
    installed, so they are not bound by the digest.
    """
    manifest = bundle.get("manifest", {}) if isinstance(bundle.get("manifest"), dict) else {}
    core = {
        "schema": bundle.get("schema"),
        "manifest": {k: v for k, v in manifest.items() if k not in ("excluded", "counts", "sensitive_scan")},
        "items": {k: sha256_bytes(v.encode("utf-8")) for k, v in sorted(bundle.get("items", {}).items()) if isinstance(v, str)},
    }
    return sha256_bytes(canonical(core).encode("utf-8"))


def export_bundle(org_home, out_path):
    pack_src, meta = load_pack_source(org_home)
    manifest, payload = build_manifest(org_home, pack_src, meta)
    items = {rel: data.decode("utf-8") for rel, data in sorted(payload.items())}
    bundle = {"schema": SCHEMA_BUNDLE, "manifest": manifest, "items": items}
    bundle["digest"] = bundle_digest(bundle)
    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(bundle, indent=2, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")
    return bundle


def load_bundle(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def verify_bundle(bundle):
    """Return a list of problems; empty means the bundle's own digest and item digests hold."""
    problems = []
    if not isinstance(bundle, dict):
        return ["bundle is not a JSON object"]
    if bundle.get("schema") != SCHEMA_BUNDLE:
        problems.append("bundle schema is %r, expected %r" % (bundle.get("schema"), SCHEMA_BUNDLE))
    manifest = bundle.get("manifest")
    if not isinstance(manifest, dict):
        problems.append("manifest: missing or not an object")
        return problems
    for key in ("id", "version", "source_org", "conditions", "maintainer", "revocation"):
        if key not in manifest or manifest[key] in ("", None, [], {}):
            problems.append("manifest.%s: missing" % key)
    items = bundle.get("items")
    if not isinstance(items, dict):
        problems.append("items: missing or not an object")
        return problems
    listed = {row.get("path"): row for row in manifest.get("included", [])}
    if set(listed) != set(items):
        problems.append("items listed in the manifest and carried in the bundle differ: %s" % sorted(set(listed) ^ set(items)))
    for rel, row in listed.items():
        text = items.get(rel)
        if not isinstance(text, str):
            continue
        digest = sha256_bytes(text.encode("utf-8"))
        if row.get("sha256") != digest:
            problems.append("item %s: digest mismatch (manifest %s, bundle %s)" % (rel, row.get("sha256"), digest))
    expected = bundle_digest(bundle)
    if bundle.get("digest") != expected:
        problems.append("bundle digest mismatch (declared %s, computed %s)" % (bundle.get("digest"), expected))
    return problems


def installed_dir(workspace, pack_id):
    return Path(workspace) / DEFAULT_INSTALL_DIR / pack_id


def state_digest(workspace):
    """A digest over the installed tree: every file path and its sha256, sorted."""
    ws = Path(workspace)
    root = ws / DEFAULT_INSTALL_DIR
    entries = []
    if root.is_dir():
        for path in sorted(root.rglob("*")):
            if path.is_file():
                rel = path.relative_to(ws).as_posix()
                entries.append([rel, sha256_file(path)])
    return sha256_bytes(canonical({"schema": SCHEMA_STATE, "files": entries}).encode("utf-8")), entries


def version_key(version):
    """Sortable key for dotted numeric versions like 1.0.0; non-numeric parts compare as text."""
    parts = []
    for piece in str(version).split("."):
        if piece.isdigit():
            parts.append((0, int(piece), ""))
        else:
            parts.append((1, 0, piece))
    return tuple(parts)


def write_report(report, path):
    if path:
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        Path(path).write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def import_bundle(bundle_path, workspace, binary=None, report_path=None):
    """Import a bundle into an empty (or already-populated) workspace.

    Returns a report dict: ok, action ("imported" | "noop" | "upgraded" | "refused"), problems,
    state_digest, replayed cases. A refused import never changes the installed tree.
    """
    ws = Path(workspace)
    ws.mkdir(parents=True, exist_ok=True)
    report = {
        "schema": "harness.orgx1.import/v1",
        "action": "",
        "ok": False,
        "problems": [],
        "replayed": [],
        "state_digest": "",
        "installed_version": "",
    }
    try:
        bundle = load_bundle(bundle_path)
    except Exception as exc:
        report["problems"].append("cannot read bundle: %s" % exc)
        report["action"] = "refused"
        report["state_digest"] = state_digest(ws)[0]
        write_report(report, report_path)
        return report
    problems = verify_bundle(bundle)
    if problems:
        report["problems"] = problems
        report["action"] = "refused"
        report["state_digest"] = state_digest(ws)[0]
        write_report(report, report_path)
        return report
    manifest = bundle["manifest"]
    pack_id, version = manifest["id"], manifest["version"]
    target = installed_dir(ws, pack_id)
    meta_path = target / "manifest.json"
    previous_version = ""

    if meta_path.is_file():
        existing = json.loads(meta_path.read_text(encoding="utf-8"))
        previous_version = existing.get("version", "")
        if existing.get("version") == version:
            if existing.get("digest") == bundle["digest"]:
                # Same bundle already installed: no-op, idempotent. State digest unchanged.
                report["action"] = "noop"
                report["ok"] = True
                report["installed_version"] = version
                report["state_digest"] = state_digest(ws)[0]
                report["replayed"] = replay_all(ws, target, binary)
                report["replay_ok"] = all(row["passed"] for row in report["replayed"])
                write_report(report, report_path)
                return report
            report["problems"].append(
                "version conflict: %s %s is installed from a different bundle digest (%s != %s); refusing to overwrite"
                % (pack_id, version, existing.get("digest"), bundle["digest"])
            )
            report["action"] = "refused"
            report["state_digest"] = state_digest(ws)[0]
            write_report(report, report_path)
            return report
        if version_key(version) < version_key(existing.get("version", "0")):
            report["problems"].append(
                "version conflict: %s %s is installed; refusing to downgrade to %s"
                % (pack_id, existing.get("version"), version)
            )
            report["action"] = "refused"
            report["state_digest"] = state_digest(ws)[0]
            write_report(report, report_path)
            return report
        if version_key(version) == version_key(existing.get("version", "0")):
            report["problems"].append(
                "version conflict: %s %s is installed with a different digest; same version cannot overwrite"
                % (pack_id, version)
            )
            report["action"] = "refused"
            report["state_digest"] = state_digest(ws)[0]
            write_report(report, report_path)
            return report

    # Fresh install or upgrade: write items and the installed manifest via a staging dir.
    action = "upgraded" if previous_version else "imported"
    target.parent.mkdir(parents=True, exist_ok=True)
    staging = Path(tempfile.mkdtemp(prefix="orgx1-install-", dir=str(target.parent)))
    try:
        for rel, text in sorted(bundle["items"].items()):
            dest = staging / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(text, encoding="utf-8")
        installed_manifest = {
            "schema": "harness.orgx1.installed/v1",
            "id": pack_id,
            "version": version,
            "digest": bundle["digest"],
            "source_org": manifest["source_org"],
            "conditions": manifest["conditions"],
            "maintainer": manifest["maintainer"],
            "revocation": manifest["revocation"],
            "installed_at": manifest.get("issued_at", ""),
            "previous_version": previous_version,
        }
        (staging / "manifest.json").write_text(
            json.dumps(installed_manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        if target.exists():
            shutil.rmtree(target)
        os.replace(str(staging), str(target))
    except Exception:
        shutil.rmtree(staging, ignore_errors=True)
        raise
    report["action"] = action
    report["ok"] = True
    report["installed_version"] = version
    report["state_digest"] = state_digest(ws)[0]
    report["replayed"] = replay_all(ws, target, binary)
    report["replay_ok"] = all(row["passed"] for row in report["replayed"])
    write_report(report, report_path)
    return report


def replay_all(ws, target, binary):
    """Replay every regression case shipped in the installed pack. Each suite lists cases with
    a fixture tree, a command and its expected exit code."""
    if binary:
        binary = str(Path(binary).resolve())
    results = []
    cases_dir = target / "items" / "regression"
    if not cases_dir.is_dir():
        return results
    for suite_file in sorted(cases_dir.glob("*.json")):
        suite = json.loads(suite_file.read_text(encoding="utf-8"))
        if suite.get("schema") != SCHEMA_SUITE:
            continue
        for case in suite.get("cases", []):
            results.append(replay_case(ws, target, suite, case, binary))
    return results


def materialize_case(ws, target, suite, case):
    """Build the case's repo in a temp dir under the workspace: fixture files + the pack's check +
    a minimal `.harness/project.toml`, because `harness prove` runs inside a project checkout."""
    work = Path(tempfile.mkdtemp(prefix="orgx1-case-", dir=str(ws)))
    for rel, text in sorted(case.get("files", {}).items()):
        dest = work / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text, encoding="utf-8")
    if not (work / ".harness" / "project.toml").is_file():
        (work / ".harness").mkdir(parents=True, exist_ok=True)
        (work / ".harness" / "project.toml").write_text(
            '[project]\nid = "orgx1-replay"\nname = "ORG-X1 replay workspace"\n\n[[dod.item]]\n'
            'id = "release-second-review"\ntext = "A release note is published only after a second seat approved it"\n'
            'run = "sh scripts/review-check.sh"\nwhen = ["releases/**", "reviews/**"]\n',
            encoding="utf-8",
        )
    check = suite.get("check")
    if check:
        src = target / "items" / check
        dest = work / case.get("check_as", "scripts/review-check.sh")
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dest)
        os.chmod(dest, 0o755)
    return work


def tail(output, keep=160):
    """The end of what a case printed. A receipt in it says how long the case took ("0.1s @<commit>"): one that took
    ten seconds or more must not move the cut by a character, or the same verdict is recorded in other words."""
    longer = sum(len(took) - len("0.1s @") for took in DURATION.findall(output))
    return output[-(keep + longer):]


def replay_case(ws, target, suite, case, binary):
    """Run one case. With a binary: `harness prove --label ... -- <command>` in a scratch home of
    its own (so the verdict is the receiver's own, never the source org's old pass). Without a
    binary: the command runs directly with `sh -c` (still deterministic)."""
    work = materialize_case(ws, target, suite, case)
    command = case.get("command", "")
    expected = int(case.get("expected_exit", 0))
    runner = "harness-prove" if binary else "direct"
    home = None
    try:
        if binary:
            home = Path(tempfile.mkdtemp(prefix="orgx1-home-", dir=str(ws)))
            env = {
                "PATH": os.environ.get("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
                "HOME": str(home / "user"),
                "HARNESS_HOME": str(home / "machine"),
                "HARNESS_ENGINEER": "replayer",
                "HARNESS_SESSION": "",
                "HARNESS_NOW": "2026-12-25T10:00:00Z",
                "LANG": "en_US.UTF-8",
                "TZ": "UTC",
                "TMPDIR": str(home / "tmp"),
                "HARNESS_APPLICATIONS": str(home / "nowhere"),
                "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_CONFIG_GLOBAL": "/dev/null",
                "GIT_TEMPLATE_DIR": "",  # without git's sample hooks: files to write, copy and delete
                "GIT_TERMINAL_PROMPT": "0",
            }
            for sub in ("user", "machine", "tmp", "nowhere"):
                (home / sub).mkdir(parents=True, exist_ok=True)
            try:
                proc = subprocess.run(
                    [str(binary), "prove", "--label", "org-x1 replay %s" % case["id"], "--", "sh", "-c", command],
                    cwd=str(work),
                    env=env,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    universal_newlines=True,
                    timeout=HANG_SECONDS,
                )
            except subprocess.TimeoutExpired:
                proc = None
            if proc is None:
                exit_code, evidence, output, proved = -1, "", "timed out after %ds" % HANG_SECONDS, False
            else:
                exit_code = proc.returncode
                evidence = ""
                for token in (proc.stdout or "").split():
                    if token.startswith("(E-") and token.endswith(")"):
                        evidence = token[1:-1]
                output = (proc.stdout or "") + (proc.stderr or "")
                proved = bool(evidence) and (
                    ("PASS" in (proc.stdout or "") and exit_code == 0) or ("FAIL(" in (proc.stdout or ""))
                )
        else:
            try:
                proc = subprocess.run(
                    ["sh", "-c", command],
                    cwd=str(work),
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    universal_newlines=True,
                    timeout=HANG_SECONDS,
                )
                exit_code, output = proc.returncode, proc.stdout + proc.stderr
            except subprocess.TimeoutExpired:
                exit_code, output = -1, "timed out after %ds" % HANG_SECONDS
            evidence = ""
            proved = False
    finally:
        shutil.rmtree(work, ignore_errors=True)
        if home is not None:
            shutil.rmtree(home, ignore_errors=True)
    return {
        "id": case["id"],
        "runner": runner,
        "expected_exit": expected,
        "exit": exit_code,
        "passed": exit_code == expected,
        "proved": proved,
        "evidence": evidence,
        "description": case.get("description", ""),
        "output_tail": tail(output.strip()),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description="ORG-X1 Org Pack export / import / state")
    sub = parser.add_subparsers(dest="command", required=True)
    p_export = sub.add_parser("export")
    p_export.add_argument("--org-home", required=True)
    p_export.add_argument("--out", required=True)
    p_import = sub.add_parser("import")
    p_import.add_argument("bundle")
    p_import.add_argument("--workspace", required=True)
    p_import.add_argument("--binary", default="")
    p_import.add_argument("--report", default="")
    p_state = sub.add_parser("state")
    p_state.add_argument("--workspace", required=True)
    args = parser.parse_args(argv)
    if args.command == "export":
        try:
            bundle = export_bundle(args.org_home, args.out)
        except SensitiveRefusal as exc:
            print(json.dumps({"ok": False, "error": str(exc), "findings": exc.findings}, indent=2, sort_keys=True))
            return 2
        print(json.dumps({"ok": True, "digest": bundle["digest"], "counts": bundle["manifest"]["counts"]}, indent=2, sort_keys=True))
        return 0
    if args.command == "import":
        report = import_bundle(args.bundle, args.workspace, binary=args.binary or None, report_path=args.report or None)
        print(json.dumps({"ok": report["ok"], "action": report["action"], "problems": report["problems"], "state_digest": report["state_digest"], "replayed": len(report["replayed"]), "replay_ok": report.get("replay_ok", False)}, indent=2, sort_keys=True))
        return 0 if report["ok"] else 3
    if args.command == "state":
        digest, entries = state_digest(args.workspace)
        print(json.dumps({"state_digest": digest, "files": len(entries)}, indent=2, sort_keys=True))
        return 0
    return 1


if __name__ == "__main__":
    sys.exit(main())
