#!/usr/bin/env python3
"""Validate the ORG-03 correction record (harness.org.correction/v1) and Org Pack candidates.

The record is the enterprise's own account of a correction: the original failure, the rule owner,
the scope of application, the version and how to revoke. The rule has one hard edge (see
docs/org-layers.md and the ORG-03 pilot): evidence, trajectories, vectors and the raw correction
text stay inside the company that received the correction; a derived rule carries references and
hashes, never the text itself.

Standard library only, Python 3.9+.

    python3 experiments/org-03/validate_record.py record.json [--sentinel MARKER] [--export DIR]
"""
import argparse
import hashlib
import json
import os
import sys

SCHEMA = "harness.org.correction/v1"


def _text(value):
    return isinstance(value, str) and value.strip() != ""


def _texts(value):
    return isinstance(value, list) and len(value) > 0 and all(_text(item) for item in value)


def _hex64(value):
    return isinstance(value, str) and len(value) == 64 and all(c in "0123456789abcdef" for c in value)


def validate(record, sentinel=None):
    """Return the list of problems with a correction record; empty means valid."""
    problems = []
    if not isinstance(record, dict):
        return ["record: must be a JSON object"]

    def need(condition, message):
        if not condition:
            problems.append(message)

    need(record.get("schema") == SCHEMA, "schema: must be %r" % SCHEMA)
    need(_text(record.get("id")), "id: missing")
    need(_text(record.get("org")), "org: missing")

    failure = record.get("original_failure")
    if not isinstance(failure, dict):
        problems.append("original_failure: missing")
    else:
        need(_text(failure.get("task")), "original_failure.task: missing")
        need(_text(failure.get("what")), "original_failure.what: missing")
        need(_texts(failure.get("evidence_ids")), "original_failure.evidence_ids: needs at least one evidence id")
        need(_text(failure.get("head")), "original_failure.head: missing")

    rule = record.get("rule")
    if not isinstance(rule, dict):
        problems.append("rule: missing")
    else:
        need(_text(rule.get("id")), "rule.id: missing")
        need(_text(rule.get("text")), "rule.text: missing")
        owner = rule.get("owner")
        if not isinstance(owner, dict):
            problems.append("rule.owner: missing")
        else:
            need(_text(owner.get("name")), "rule.owner.name: missing")
            need(_text(owner.get("role")), "rule.owner.role: missing")
            need(_text(owner.get("org")), "rule.owner.org: missing")
        scope = rule.get("scope")
        if not isinstance(scope, dict):
            problems.append("rule.scope: missing")
        else:
            need(_texts(scope.get("paths")), "rule.scope.paths: missing")
            need(_text(scope.get("command")), "rule.scope.command: missing")
        version = rule.get("version")
        ok_version = (isinstance(version, str) and version.strip() != "") or (
            isinstance(version, int) and not isinstance(version, bool) and version >= 1
        )
        need(ok_version, "rule.version: missing")

    revoke = record.get("revoke")
    if not isinstance(revoke, dict):
        problems.append("revoke: missing")
    else:
        need(_texts(revoke.get("steps")), "revoke.steps: missing")
        need(_text(revoke.get("restores")), "revoke.restores: missing")
        need(_text(revoke.get("requires_human")), "revoke.requires_human: missing")

    correction = record.get("correction")
    if not isinstance(correction, dict):
        problems.append("correction: missing")
    else:
        need(_text(correction.get("message_id")), "correction.message_id: missing")
        need(_text(correction.get("lesson")), "correction.lesson: missing")
        need(_text(correction.get("memory")), "correction.memory: missing")
        need(_text(correction.get("check")), "correction.check: missing")
        need(_text(correction.get("bad_evidence")), "correction.bad_evidence: missing")
        need(_text(correction.get("good_evidence")), "correction.good_evidence: missing")
        bad_exit = correction.get("bad_exit")
        good_exit = correction.get("good_exit")
        need(isinstance(bad_exit, int) and not isinstance(bad_exit, bool) and bad_exit != 0,
             "correction.bad_exit: the check must fail on the tree of the original failure")
        need(good_exit == 0 and not isinstance(good_exit, bool),
             "correction.good_exit: the check must pass on the tree with the correction applied")
        need(correction.get("verified") is True,
             "correction.verified: the check was not proven red on the failure tree and green on the fixed tree")

    boundary = record.get("data_boundary")
    if not isinstance(boundary, dict):
        problems.append("data_boundary: missing")
    else:
        need(_texts(boundary.get("private_to_a")), "data_boundary.private_to_a: missing")
        need(_hex64(boundary.get("sentinel_sha256")), "data_boundary.sentinel_sha256: must be 64 lower-case hex")

    candidate = record.get("org_pack_candidate")
    if not isinstance(candidate, dict):
        problems.append("org_pack_candidate: missing")
    else:
        need(_text(candidate.get("id")), "org_pack_candidate.id: missing")
        need(_text(candidate.get("domain")), "org_pack_candidate.domain: missing")
        need(_text(candidate.get("extends")), "org_pack_candidate.extends: a custom domain must extend a shared domain")
        bindings = candidate.get("bindings")
        need(isinstance(bindings, int) and not isinstance(bindings, bool) and bindings >= 5,
             "org_pack_candidate.bindings: fewer than 5 bindings")
        need(candidate.get("in_force") is False,
             "org_pack_candidate.in_force: a candidate is not in force before the owner approves it")

    if sentinel:
        text = json.dumps(record, sort_keys=True, ensure_ascii=False)
        need(sentinel not in text,
             "data_boundary: the raw correction text (sentinel) leaked into the record; keep the raw text in "
             "A's inbox and memory and record only its sha256")
    return problems


def scan_text(root, needle):
    """Return {relative path: occurrences} for every file under root that contains needle."""
    hits = {}
    root = os.path.abspath(root)
    for base, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if d not in (".git", "__pycache__"))
        for name in sorted(files):
            path = os.path.join(base, name)
            try:
                with open(path, "rb") as fh:
                    data = fh.read()
            except OSError:
                continue
            count = data.count(needle.encode("utf-8"))
            if count:
                hits[os.path.relpath(path, root)] = count
    return hits


def validate_export(export_dir, sentinel):
    """Every file of the export bundle must be free of the sentinel; empty means clean."""
    if not os.path.isdir(export_dir):
        return ["export: %s is not a directory" % export_dir]
    problems = []
    for rel, count in sorted(scan_text(export_dir, sentinel).items()):
        problems.append("export: %s contains the sentinel (%d times); the raw correction text stays in A" % (rel, count))
    return problems


def front_matter(text):
    if not text.startswith("---\n"):
        return None, text
    rest = text[4:]
    if "\n---\n" not in rest:
        return None, text
    head, body = rest.split("\n---\n", 1)
    meta = {}
    for line in head.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if ":" not in line:
            return None, text
        key, value = line.split(":", 1)
        value = value.strip()
        if value.startswith("[") and value.endswith("]"):
            inner = value[1:-1].strip()
            meta[key.strip()] = [v.strip().strip('"').strip("'") for v in inner.split(",") if v.strip()] if inner else []
        else:
            meta[key.strip()] = value.strip('"').strip("'")
    return meta, body


def parse_manifest(text):
    """Parse the manifest.toml subset this pilot writes: [org] keys and [[pack]] entries."""
    org = {}
    packs = []
    section = None
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line == "[org]":
            section = org
            continue
        if line == "[[pack]]":
            packs.append({})
            section = packs[-1]
            continue
        if line.startswith("[") and line.endswith("]"):
            section = None
            continue
        if "=" not in line or section is None:
            continue
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip()
        if value.startswith('"') and value.endswith('"'):
            section[key] = value[1:-1]
        elif value.startswith("[") and value.endswith("]"):
            inner = value[1:-1].strip()
            section[key] = [v.strip().strip('"') for v in inner.split(",") if v.strip()] if inner else []
        elif value in ("true", "false"):
            section[key] = value == "true"
        else:
            try:
                section[key] = int(value)
            except ValueError:
                section[key] = value
    return org, packs


def validate_pack(pack_dir, draft):
    """Check an Org Pack (or candidate) against the MECE shape the pilot relies on.

    draft=True: approval.json must say the candidate is not approved and not in force.
    draft=False: approval.json must name the owner who approved the pack and say it is in force.
    """
    pack_dir = os.path.abspath(pack_dir)
    problems = []
    manifest_path = os.path.join(pack_dir, "manifest.toml")
    if not os.path.isfile(manifest_path):
        return ["manifest.toml: missing in %s" % pack_dir]
    with open(manifest_path, "r", encoding="utf-8") as fh:
        org, packs = parse_manifest(fh.read())
    if not _text(org.get("id")):
        problems.append("manifest: [org].id missing")
    if not _text(org.get("name")):
        problems.append("manifest: [org].name missing")
    if not _text(org.get("version")):
        problems.append("manifest: [org].version missing")
    if not _text(org.get("rev")):
        problems.append("manifest: [org].rev missing")
    if not 3 <= len(packs) <= 9:
        problems.append("manifest: %d packs; expected 3-9" % len(packs))
    ids = {}
    for pack in packs:
        pid = pack.get("id", "")
        kind = pack.get("kind", "")
        path = pack.get("path", "")
        if not _text(pid):
            problems.append("manifest: a pack entry has no id")
            continue
        if pid in ids:
            problems.append("manifest: duplicate pack id %r" % pid)
        ids[pid] = pack
        if kind not in ("craft", "stack", "domain"):
            problems.append("manifest: pack %r has unknown kind %r" % (pid, kind))
        if kind == "craft" and path != "craft/" + pid:
            problems.append("manifest: craft pack %r path is %r" % (pid, path))
        if kind == "stack" and path != "stacks/" + pid:
            problems.append("manifest: stack pack %r path is %r" % (pid, path))
        if kind == "domain":
            scope = pack.get("scope", "")
            if scope not in ("shared", "custom"):
                problems.append("manifest: domain pack %r has unknown scope %r" % (pid, scope))
            if scope == "shared" and path != "domains/shared/" + pid:
                problems.append("manifest: shared domain %r path is %r" % (pid, path))
            if scope == "custom" and path != "domains/custom/" + pid:
                problems.append("manifest: custom domain %r path is %r" % (pid, path))
    domains = [p for p in packs if p.get("kind") == "domain"]
    if not 5 <= len(domains) <= 9:
        problems.append("manifest: %d domain ids; expected 5-9" % len(domains))
    for pack in domains:
        if pack.get("scope") != "custom":
            continue
        extends = pack.get("extends") or []
        if not extends:
            problems.append("manifest: custom domain %r extends no shared domain" % pack.get("id"))
        for parent in extends:
            if ids.get(parent, {}).get("kind") != "domain" or ids.get(parent, {}).get("scope") != "shared":
                problems.append("manifest: custom domain %r extends %r which is not a shared domain in this pack"
                                % (pack.get("id"), parent))
    # bodies and bindings
    for pack in packs:
        pid = pack.get("id", "")
        path = pack.get("path", "")
        body_path = os.path.join(pack_dir, path, pid + ".md")
        if not os.path.isfile(body_path):
            problems.append("body: %s/%s.md is missing" % (path, pid))
            continue
        with open(body_path, "r", encoding="utf-8") as fh:
            meta, body = front_matter(fh.read())
        if meta is None:
            problems.append("body: %s has no front matter" % body_path)
            continue
        if meta.get("name") != pid:
            problems.append("body: %s name is %r, manifest says %r" % (body_path, meta.get("name"), pid))
        if meta.get("kind") != pack.get("kind"):
            problems.append("body: %s kind is %r, manifest says %r" % (body_path, meta.get("kind"), pack.get("kind")))
        if pack.get("kind") == "domain" and meta.get("scope") != pack.get("scope"):
            problems.append("body: %s scope is %r, manifest says %r" % (body_path, meta.get("scope"), pack.get("scope")))
        if pack.get("kind") == "domain" and pack.get("scope") == "custom":
            if not isinstance(meta.get("extends"), list) or sorted(meta.get("extends")) != sorted(pack.get("extends") or []):
                problems.append("body: %s extends %r, manifest says %r"
                                % (body_path, meta.get("extends"), pack.get("extends")))
        if not _text(meta.get("load_when")) or len(meta.get("load_when", "")) <= 10:
            problems.append("body: %s load_when is missing or too short" % body_path)
        if not body.lstrip("\n").startswith("# "):
            problems.append("body: %s does not open with a # title" % body_path)
        bindings = os.path.join(pack_dir, path, "bindings")
        if os.path.isdir(bindings):
            if pack.get("scope") != "custom":
                problems.append("bindings: %s is under a non-custom pack" % bindings)
            names = sorted(n for n in os.listdir(bindings))
            md = [n for n in names if n.endswith(".md")]
            if len(md) != len(names):
                problems.append("bindings: %s holds a non-markdown file" % bindings)
            if not 5 <= len(md) <= 9:
                problems.append("bindings: %s holds %d files; expected 5-9" % (bindings, len(md)))
    # orphans: every directory under craft/, stacks/, domains/shared/, domains/custom/ is a pack
    expected = set(os.path.normpath(p.get("path", "")) for p in packs)
    for tree in ("craft", "stacks", "domains/shared", "domains/custom"):
        base = os.path.join(pack_dir, tree)
        if not os.path.isdir(base):
            continue
        for name in sorted(os.listdir(base)):
            sub = os.path.join(base, name)
            if os.path.isdir(sub):
                rel = os.path.normpath(os.path.join(tree, name))
                if rel not in expected:
                    problems.append("orphan: %s is not listed in the manifest" % rel)
    # approval.json
    approval_path = os.path.join(pack_dir, "approval.json")
    if not os.path.isfile(approval_path):
        problems.append("approval.json: missing")
    else:
        try:
            with open(approval_path, "r", encoding="utf-8") as fh:
                approval = json.load(fh)
        except ValueError as exc:
            problems.append("approval.json: not JSON (%s)" % exc)
            approval = {}
        if draft:
            if approval.get("approved") is not False or approval.get("in_force") is not False:
                problems.append("approval.json: a candidate must say approved=false and in_force=false")
            if approval.get("status") not in ("candidate", "draft"):
                problems.append("approval.json: a candidate must have status candidate or draft")
        else:
            if approval.get("approved") is not True or approval.get("in_force") is not True:
                problems.append("approval.json: a pack in force must say approved=true and in_force=true")
            if not _text(approval.get("approved_by")):
                problems.append("approval.json: a pack in force must name approved_by")
            if not _text(approval.get("rule_owner")):
                problems.append("approval.json: a pack in force must name rule_owner")
    # site.project.toml (text checks; the pack parser is for the manifest)
    site_path = os.path.join(pack_dir, "site.project.toml")
    if not os.path.isfile(site_path):
        problems.append("site.project.toml: missing")
    else:
        with open(site_path, "r", encoding="utf-8") as fh:
            site = fh.read()
        if "verify = " not in site:
            problems.append("site.project.toml: [gates].verify missing")
        for pid, pack in ids.items():
            if pack.get("kind") == "domain" and ('"%s"' % pid) not in site:
                problems.append("site.project.toml: domain id %r is not bound" % pid)
        if "[[dod.item]]" in site and 'id = "release-title"' not in site and 'id = "release-second-review"' not in site:
            problems.append("site.project.toml: a dod item has no known id")
    if not os.path.isfile(os.path.join(pack_dir, "README.md")):
        problems.append("README.md: missing")
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("record", help="path to a harness.org.correction/v1 JSON record")
    parser.add_argument("--sentinel", default="", help="the unique marker from A's correction text")
    parser.add_argument("--export", default="", help="export bundle directory that must be free of the sentinel")
    parser.add_argument("--pack", action="append", default=[], help="pack directory to validate (DIR or DIR=draft|in-force)")
    args = parser.parse_args(argv)

    problems = []
    try:
        with open(args.record, "r", encoding="utf-8") as fh:
            record = json.load(fh)
    except (OSError, ValueError) as exc:
        problems.append("record: cannot read %s (%s)" % (args.record, exc))
        record = None
    if record is not None:
        problems.extend(validate(record, args.sentinel or None))
    if args.sentinel and args.export:
        problems.extend(validate_export(args.export, args.sentinel))
    for spec in args.pack:
        if "=" in spec:
            path, mode = spec.rsplit("=", 1)
        else:
            path, mode = spec, "in-force"
        problems.extend("%s: %s" % (os.path.basename(os.path.normpath(path)), p)
                        for p in validate_pack(path, draft=(mode == "draft")))

    report = {"schema": "harness.org03.validation/v1", "ok": not problems, "problems": problems}
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if not problems else 1


if __name__ == "__main__":
    sys.exit(main())
