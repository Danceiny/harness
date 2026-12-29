#!/usr/bin/env python3
"""Method-pack import for ORG-X2 (issue #160): the target organization decides.

A method pack is a versioned, digest-bound directory exported by a source organization:

  manifest.json        schema `harness.org-x2.method-pack/v1`: every generic file with its
                       sha256, every source-organization special with its sha256, the rules the
                       pack offers (each `default_state: disabled`, `enabled_by: target_org`),
                       and `auto_applied_on_import: []`.
  <generic files>      approval-gap.py, hypothesis.json, policy.example.json,
                       synthetic-cases.json, synthetic-tests.py, publish-gated.sh
  source-specials/     review-check.sh, publish-gated.sh, release-review.md and
                       helioscope-press.policy.json: the source organization's hardcoded check,
                       gate, rule document and policy values. They are kept in the pack for
                       provenance and are NEVER copied, installed or enabled.

The rules of an import:
  * `verify_pack()` checks every digest in the manifest and refuses a missing, tampered or
    unlisted file, and refuses generic files that name the source organization.
  * `plan_import()` computes what an import would install. With no `enable_rules` nothing is
    installed and the repository does not change: importing a pack never auto-applies a rule. A
    rule can only be enabled if the manifest offers it. The target supplies its own local
    policy; a policy whose `org` names another organization is refused.
  * `apply_import()` stages the generic pack files under `.harness/method-packs/<id>/` and, for
    each enabled rule, installs the rule's files and adds its Definition-of-Done items to
    `.harness/project.toml`. Applying the same plan twice changes nothing; no source special is
    ever installed or copied.
  * `rollback_import()` removes what the plan installed, restores the base publish script and
    removes the staged pack; given a snapshot taken before the import, the repository returns
    byte for byte to that state (its prior state digest).

Standard library only, Python 3.9+. Nothing here touches a real harness home or a real
repository.
"""
import hashlib
import json
import pathlib
import re

PACK_SCHEMA = "harness.org-x2.method-pack/v1"
PLAN_SCHEMA = "harness.org-x2.import-plan/v1"
POLICY_SCHEMAS = ("harness.approval-gap.policy/v1", "harness.approval-gap.policy/v2")
SPECIALS_DIR = "source-specials"
METHOD_PACKS_DIR = ".harness/method-packs"


class PackError(Exception):
    pass


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return sha256_bytes(pathlib.Path(path).read_bytes())


def load_manifest(pack_dir):
    path = pathlib.Path(pack_dir) / "manifest.json"
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise PackError("cannot read pack manifest: %s" % exc)
    if not isinstance(doc, dict) or doc.get("schema") != PACK_SCHEMA:
        raise PackError("manifest must be a JSON object with schema %r" % PACK_SCHEMA)
    if not doc.get("id") or not isinstance(doc.get("version"), int) or isinstance(doc.get("version"), bool):
        raise PackError("manifest needs an id and an integer version")
    if not isinstance(doc.get("files"), dict) or not isinstance(doc.get("source_specials"), dict):
        raise PackError("manifest needs files and source_specials maps")
    if doc.get("auto_applied_on_import") != []:
        raise PackError("a method pack must declare auto_applied_on_import: []")
    rules = doc.get("rules")
    if not isinstance(rules, list) or not rules:
        raise PackError("manifest needs at least one offered rule")
    for rule in rules:
        if not isinstance(rule, dict) or not rule.get("id"):
            raise PackError("every offered rule needs an id")
        if rule.get("default_state") != "disabled" or rule.get("enabled_by") != "target_org":
            raise PackError("rule %s must be disabled by default and enabled by the target org" % rule.get("id"))
    return doc


def verify_pack(pack_dir):
    """Check every digest and that the pack holds no unlisted file. Returns the manifest."""
    pack_dir = pathlib.Path(pack_dir)
    manifest = load_manifest(pack_dir)
    for name, digest in sorted(manifest["files"].items()):
        path = pack_dir / name
        if not path.is_file() or "/" in name or "\\" in name:
            raise PackError("pack file missing: %s" % name)
        if sha256_file(path) != digest:
            raise PackError("pack file tampered: %s" % name)
    allowed = set(manifest["files"]) | {"manifest.json"}
    for name, digest in sorted(manifest["source_specials"].items()):
        if not name.startswith(SPECIALS_DIR + "/"):
            raise PackError("source special must live under %s/: %s" % (SPECIALS_DIR, name))
        path = pack_dir / name
        if not path.is_file() or sha256_file(path) != digest:
            raise PackError("source special missing or tampered: %s" % name)
        allowed.add(SPECIALS_DIR)
    for entry in sorted(pack_dir.iterdir()):
        if entry.name not in allowed:
            raise PackError("unlisted file in pack: %s" % entry.name)
    specials_dir = pack_dir / SPECIALS_DIR
    if specials_dir.is_dir():
        for path in sorted(specials_dir.iterdir()):
            rel = SPECIALS_DIR + "/" + path.name
            if rel not in manifest["source_specials"]:
                raise PackError("unlisted source special in pack: %s" % rel)
    # the generic files stay abstract: no source organization name in them
    source = str(manifest.get("source_org", "")).lower()
    if source:
        for name in manifest["files"]:
            text = (pack_dir / name).read_text(encoding="utf-8", errors="replace").lower()
            if source in text:
                raise PackError("generic pack file %s names the source org %r" % (name, source))
    return manifest


def validate_local_policy(doc, target_org):
    """The target org's own policy: it must name the target org and the checker's schema."""
    if not isinstance(doc, dict):
        raise PackError("local policy must be a JSON object")
    if doc.get("schema") not in POLICY_SCHEMAS:
        raise PackError("local policy schema must be one of %s" % (POLICY_SCHEMAS,))
    if doc.get("org") != target_org:
        raise PackError(
            "local policy names org %r, not the target org %r: a source org's policy values are never applied to another org"
            % (doc.get("org"), target_org)
        )
    if not isinstance(doc.get("requires_approval"), bool):
        raise PackError("local policy requires_approval must be true or false")
    if doc["requires_approval"]:
        for key in ("subject_glob", "approval_glob", "subject_key", "approver_key", "decision_key", "approved_value"):
            if not isinstance(doc.get(key), str) or not doc[key].strip():
                raise PackError("local policy with requires_approval true needs %s" % key)
    return doc


def dirname_of(pattern):
    pattern = str(pattern).replace("\\", "/")
    head = pattern.rsplit("/", 1)[0] if "/" in pattern else ""
    return head.strip("/")


def rule_binding(rule, manifest, policy):
    """The Definition-of-Done item and files one enabled offered rule binds, from the target's policy."""
    if not rule.get("needs_local_policy"):
        raise PackError("rule %s has no known binding without a local policy" % rule["id"])
    when = []
    for key in ("subject_glob", "approval_glob"):
        directory = dirname_of(policy.get(key, ""))
        if directory and directory + "/**" not in when:
            when.append(directory + "/**")
    checker = rule.get("checker", "approval-gap.py")
    gate = rule.get("gate", "publish-gated.sh")
    for name in (checker, gate):
        if name not in manifest["files"]:
            raise PackError("rule %s names %s, which is not a generic file of the pack" % (rule["id"], name))
    item = {
        "id": rule["id"],
        "text": rule.get("text", "No approval gap under the local policy"),
        "run": "python3 scripts/%s --policy scripts/policy.json" % checker,
        "when": when,
    }
    install = {
        "scripts/approval-gap.py": {"pack_file": checker, "sha256": manifest["files"][checker]},
        "scripts/publish.sh": {"pack_file": gate, "sha256": manifest["files"][gate]},
    }
    return item, install


def plan_import(pack_dir, target_org, enable_rules=(), local_policy=None):
    """What importing this pack into target_org would install. Nothing is installed here."""
    pack_dir = pathlib.Path(pack_dir)
    manifest = verify_pack(pack_dir)
    offered = {rule["id"]: rule for rule in manifest["rules"]}
    requested = list(enable_rules)
    unknown = [name for name in requested if name not in offered]
    if unknown:
        raise PackError("the pack offers no rule %s (offered: %s)" % (", ".join(unknown), ", ".join(sorted(offered))))
    install = {}
    items = []
    policy = None
    if requested:
        if local_policy is None:
            raise PackError("enabling %s needs the target org's own local policy" % ", ".join(requested))
        policy = validate_local_policy(local_policy, target_org)
        for name in sorted(requested):
            item, rule_install = rule_binding(offered[name], manifest, policy)
            items.append(item)
            install.update(rule_install)
        policy_bytes = (json.dumps(policy, indent=2, sort_keys=True) + "\n").encode("utf-8")
        install["scripts/policy.json"] = {"pack_file": None, "sha256": sha256_bytes(policy_bytes)}
    return {
        "schema": PLAN_SCHEMA,
        "pack": manifest["id"],
        "pack_version": manifest["version"],
        "pack_manifest_sha256": sha256_file(pack_dir / "manifest.json"),
        "target_org": target_org,
        "enabled_rules": sorted(requested),
        "install": install,
        "items": items,
        "local_policy": policy,
        "replaced_files": ["scripts/publish.sh"] if requested else [],
        "source_specials_installed": [],
        "source_specials_ignored": sorted(manifest["source_specials"]),
    }


def parse_items(toml_text):
    """The [[dod.item]] tables of a project.toml: id, text, run, when (a tiny parser, no TOML library)."""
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
        key, value = [part.strip() for part in line.split("=", 1)]
        if value.startswith("["):
            current[key] = re.findall(r'"([^"]*)"', value)
        else:
            current[key] = value.strip('"')
    return items


def _toml_value(value):
    if isinstance(value, list):
        return "[" + ", ".join('"%s"' % v for v in value) + "]"
    return '"%s"' % value


def _append_item(toml_text, item):
    for existing in parse_items(toml_text):
        if existing.get("id") != item["id"]:
            continue
        if all(existing.get(key) == item[key] for key in ("text", "run", "when")):
            return toml_text, False
        raise PackError(
            "the contract already has a different item %s; the target org decides whether to replace it" % item["id"]
        )
    block = ["[[dod.item]]"]
    for key in ("id", "text", "run", "when"):
        block.append("%s = %s" % (key, _toml_value(item[key])))
    sep = "" if toml_text.endswith("\n") else "\n"
    return toml_text + sep + "\n" + "\n".join(block) + "\n", True


def _remove_item(toml_text, item_id):
    lines = toml_text.splitlines(keepends=True)
    out = []
    i = 0
    removed = False
    while i < len(lines):
        if lines[i].strip() == "[[dod.item]]":
            j = i + 1
            while j < len(lines) and not lines[j].startswith("[") and lines[j].strip() != "":
                j += 1
            block = "".join(lines[i:j])
            if 'id = "%s"' % item_id in block:
                removed = True
                i = j
                if i < len(lines) and lines[i].strip() == "":
                    i += 1
                continue
        out.append(lines[i])
        i += 1
    if not removed:
        return toml_text, False
    text = "".join(out)
    return (text.rstrip("\n") + "\n" if text.strip() else ""), True


def _content_of(pack_dir, manifest, target_rel, spec, policy):
    if not target_rel.startswith("scripts/"):
        raise PackError("a plan may only install under scripts/: %s" % target_rel)
    if ".." in target_rel.split("/"):
        raise PackError("a plan path leaves the repository: %s" % target_rel)
    pack_file = spec.get("pack_file")
    if pack_file is None:
        if target_rel != "scripts/policy.json" or policy is None:
            raise PackError("only scripts/policy.json may be generated from the target org's policy")
        return (json.dumps(policy, indent=2, sort_keys=True) + "\n").encode("utf-8")
    if pack_file in manifest["source_specials"] or pack_file.startswith(SPECIALS_DIR + "/"):
        raise PackError("a source organization's special (%s) is never installed by an import" % pack_file)
    if pack_file not in manifest["files"]:
        raise PackError("plan names %s, which is not a generic file of the pack" % pack_file)
    return (pathlib.Path(pack_dir) / pack_file).read_bytes()


def _check_plan_fresh(pack_dir, manifest, plan):
    if not isinstance(plan, dict) or plan.get("schema") != PLAN_SCHEMA:
        raise PackError("not an import plan")
    if plan.get("pack") != manifest["id"] or plan.get("pack_version") != manifest["version"]:
        raise PackError("plan was made for another pack")
    if plan.get("pack_manifest_sha256") != sha256_file(pathlib.Path(pack_dir) / "manifest.json"):
        raise PackError("plan was made for another pack manifest")
    if plan.get("source_specials_installed") != []:
        raise PackError("a plan cannot install source-organization specials")
    if plan["install"] and not plan["enabled_rules"]:
        raise PackError("install files without an enabled rule")


def apply_import(pack_dir, repo, plan):
    """Stage the generic pack, install what the plan enables. Idempotent."""
    pack_dir = pathlib.Path(pack_dir)
    repo = pathlib.Path(repo)
    manifest = verify_pack(pack_dir)
    _check_plan_fresh(pack_dir, manifest, plan)
    changed = []
    staged = []
    if not plan["install"]:
        # no rule was enabled by the target: the import installs nothing and writes nothing
        return {
            "installed": [],
            "staged": [],
            "items": [],
            "changed": [],
            "enabled_rules": [],
            "note": "no rule enabled by the target organization: pack verified, nothing installed",
        }
    for target_rel, spec in sorted(plan["install"].items()):
        content = _content_of(pack_dir, manifest, target_rel, spec, plan.get("local_policy"))
        if sha256_bytes(content) != spec.get("sha256"):
            raise PackError("plan digest mismatch for %s" % target_rel)
        target = repo / target_rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.exists() or target.read_bytes() != content:
            target.write_bytes(content)
            changed.append(target_rel)
    # stage the generic files for provenance; no source special is ever copied
    stage_dir = repo / METHOD_PACKS_DIR / manifest["id"]
    stage_dir.mkdir(parents=True, exist_ok=True)
    for name in sorted(manifest["files"]):
        content = (pack_dir / name).read_bytes()
        target = stage_dir / name
        rel = target.relative_to(repo).as_posix()
        staged.append(rel)
        if not target.exists() or target.read_bytes() != content:
            target.write_bytes(content)
            changed.append(rel)
    manifest_copy = json.loads((pack_dir / "manifest.json").read_text(encoding="utf-8"))
    manifest_copy["source_specials_installed"] = []
    target = stage_dir / "manifest.json"
    content = (json.dumps(manifest_copy, indent=2, sort_keys=True) + "\n").encode("utf-8")
    rel = target.relative_to(repo).as_posix()
    staged.append(rel)
    if not target.exists() or target.read_bytes() != content:
        target.write_bytes(content)
        changed.append(rel)
    if plan["items"]:
        toml_path = repo / ".harness" / "project.toml"
        text = toml_path.read_text(encoding="utf-8")
        for item in plan["items"]:
            text, added = _append_item(text, item)
            if added:
                changed.append(".harness/project.toml#" + item["id"])
        toml_path.write_text(text, encoding="utf-8")
    return {
        "installed": sorted(plan["install"]),
        "staged": sorted(staged),
        "items": [item["id"] for item in plan["items"]],
        "changed": changed,
        "enabled_rules": plan["enabled_rules"],
    }


def snapshot_state(repo):
    """Every state file of the repository, in memory: {rel: bytes} (same file set as state_digest)."""
    return {rel: path.read_bytes() for rel, path in tree_files(repo)}


def restore_state(repo, snapshot):
    """Restore the repository to a snapshot taken by snapshot_state; returns removed and restored."""
    repo = pathlib.Path(repo)
    removed = []
    restored = []
    current = {rel: path for rel, path in tree_files(repo)}
    for rel, path in sorted(current.items()):
        if rel not in snapshot:
            path.unlink()
            removed.append(rel)
    for rel, content in sorted(snapshot.items()):
        target = repo / rel
        if not target.exists() or target.read_bytes() != content:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(content)
            restored.append(rel)
    for directory in sorted((p for p in repo.rglob("*") if p.is_dir()), key=lambda p: len(str(p)), reverse=True):
        rel_parts = directory.relative_to(repo).parts
        if rel_parts[0] in (".git", "dist"):
            continue
        if not any(directory.iterdir()):
            directory.rmdir()
    return {"removed": removed, "restored": restored}


def rollback_import(repo, plan, base_publish_text=None, snapshot=None):
    """Undo an import. With a snapshot taken before the import, the repository returns byte for
    byte to that state (prior state digest); without one, the plan's own files are removed and
    the publish script is restored to base_publish_text."""
    repo = pathlib.Path(repo)
    if snapshot is not None:
        return restore_state(repo, snapshot)
    removed = []
    for rel in sorted(plan["install"]):
        path = repo / rel
        if rel == "scripts/publish.sh":
            if path.read_text(encoding="utf-8") != base_publish_text:
                path.write_text(base_publish_text, encoding="utf-8")
                removed.append("scripts/publish.sh (restored to base)")
        elif path.exists():
            path.unlink()
            removed.append(rel)
    stage_dir = repo / METHOD_PACKS_DIR / plan["pack"]
    if stage_dir.is_dir():
        for path in sorted(stage_dir.iterdir()):
            if path.is_file():
                path.unlink()
                removed.append(path.relative_to(repo).as_posix())
        stage_dir.rmdir()
        removed.append(METHOD_PACKS_DIR + "/" + plan["pack"] + "/")
        packs_root = repo / METHOD_PACKS_DIR
        if packs_root.is_dir() and not any(packs_root.iterdir()):
            packs_root.rmdir()
        harness_dir = repo / ".harness"
        if harness_dir.is_dir() and not any(harness_dir.iterdir()):
            harness_dir.rmdir()
    if plan["items"]:
        toml_path = repo / ".harness" / "project.toml"
        if toml_path.is_file():
            text = toml_path.read_text(encoding="utf-8")
            for item in plan["items"]:
                text, gone = _remove_item(text, item["id"])
                if gone:
                    removed.append(".harness/project.toml#" + item["id"])
            toml_path.write_text(text, encoding="utf-8")
    return {"removed": removed}


def tree_files(repo):
    """Repository files that make up its state: no build output, no bytecode."""
    repo = pathlib.Path(repo)
    found = []
    for path in sorted(repo.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(repo).as_posix()
        parts = rel.split("/")
        if parts[0] in ("dist", ".git") or "__pycache__" in parts or rel.endswith(".pyc"):
            continue
        found.append((rel, path))
    return found


def state_digest(repo):
    """SHA-256 over sorted (relative path, content digest) of the repo's state files."""
    h = hashlib.sha256()
    files = tree_files(repo)
    for rel, path in files:
        h.update(rel.encode("utf-8") + b"\0" + sha256_file(path).encode("ascii") + b"\n")
    return h.hexdigest(), len(files)


def export_pack(pack_dir, out_dir):
    """Copy a verified method pack into a bundle directory (the exported artifact).

    Source-organisation specials travel only under `source-specials/` for provenance and the
    bundle's manifest says so; nothing in the bundle is executable by an import unless the target
    enables an offered rule with its own local policy.
    """
    pack_dir = pathlib.Path(pack_dir)
    out_dir = pathlib.Path(out_dir)
    manifest = verify_pack(pack_dir)
    if out_dir.exists():
        import shutil
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)
    for name in sorted(manifest["files"]):
        (out_dir / name).write_bytes((pack_dir / name).read_bytes())
    specials_out = out_dir / SPECIALS_DIR
    specials_out.mkdir()
    for rel in sorted(manifest["source_specials"]):
        (out_dir / rel).write_bytes((pack_dir / rel).read_bytes())
    bundle_manifest = json.loads((pack_dir / "manifest.json").read_text(encoding="utf-8"))
    bundle_manifest["exported_from"] = manifest.get("source_org", "")
    bundle_manifest["source_specials_installed_on_import"] = []
    (out_dir / "manifest.json").write_text(
        json.dumps(bundle_manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    exported = {
        "id": manifest["id"],
        "version": manifest["version"],
        "source_org": manifest.get("source_org", ""),
        "files": sorted(manifest["files"]),
        "source_specials": sorted(manifest["source_specials"]),
        "auto_applied_on_import": [],
        "bundle_manifest_sha256": sha256_file(out_dir / "manifest.json"),
    }
    return exported


def pack_digest(pack_dir):
    """SHA-256 over the manifest and every generic file and source special of the pack."""
    pack_dir = pathlib.Path(pack_dir)
    manifest = verify_pack(pack_dir)
    h = hashlib.sha256()
    h.update((pack_dir / "manifest.json").read_bytes())
    for name in sorted(manifest["files"]):
        h.update(name.encode("utf-8") + b"\0" + sha256_file(pack_dir / name).encode("ascii") + b"\n")
    for name in sorted(manifest["source_specials"]):
        h.update(name.encode("utf-8") + b"\0" + sha256_file(pack_dir / name).encode("ascii") + b"\n")
    return h.hexdigest()


def main(argv=None):
    import argparse
    parser = argparse.ArgumentParser(description="ORG-X2 method-pack export/import/rollback (the target org decides)")
    sub = parser.add_subparsers(dest="command", required=True)
    ex = sub.add_parser("export", help="verify a method pack and write a bundle directory")
    ex.add_argument("pack")
    ex.add_argument("--out", required=True)
    st = sub.add_parser("state", help="print the repository's state digest")
    st.add_argument("--repo", required=True)
    args = parser.parse_args(argv)
    if args.command == "export":
        exported = export_pack(args.pack, args.out)
        import json as _json
        print(_json.dumps(exported, sort_keys=True))
        return 0
    if args.command == "state":
        digest, count = state_digest(args.repo)
        import json as _json
        print(_json.dumps({"state_digest": digest, "files": count}, sort_keys=True))
        return 0
    return 2


if __name__ == "__main__":
    import sys
    sys.exit(main())
