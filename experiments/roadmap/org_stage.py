"""Transfer a data-only VER regression between synthetic organizations."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
# Both experiments have a module named pack. Keep their namespaces separate.
x1 = SimpleNamespace(**runpy.run_path(str(HERE.parent / "org-x1/pack.py")))
x2 = SimpleNamespace(**runpy.run_path(str(HERE.parent / "org-x2/pack.py")))
sys.path.insert(0, str(HERE.parent / "ver-02"))
import verifier

CONTRACT = "revision-equality/v1"
FIELDS = ("case_id", "expected", "observed", "rule_id", "regression_id")


def export(row, root):
    case = {key: row[key] for key in FIELDS}
    if not all(isinstance(v, str) and v.strip() for v in case.values()):
        raise ValueError("incomplete regression")
    if case["expected"] == case["observed"]:
        raise ValueError("expected a wrong revision")
    candidate = row["candidate"]
    if (verifier.check_rule_version(candidate)
            or verifier.version_digest(candidate) != row["verifier"]["candidate_digest"]):
        raise ValueError("candidate does not match the trial")
    assets = {"acceptance/contract.json": {"requires": CONTRACT},
              "rules/candidate.json": candidate,
              "regression/case.json": case}
    source = root / "source" / "org-pack"
    digests = {}
    for name, content in assets.items():
        path = source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(x1.canonical(content), encoding="utf-8")
        digests[name] = x1.sha256_file(path)
    verifier.write_json(source / "pack.json", {
        "id": "api-revision", "version": "1.0.0", "source_org": "source-lab",
        "conditions": {"requires": CONTRACT}, "maintainer": "fixture-owner",
        "revocation": {"method": "remove the trial directory"},
        "approval": {"approved_by": "fixture-owner", "items": digests},
    })
    bundle_path = root / "bundle.json"
    bundle = x1.export_bundle(source.parent, bundle_path)
    if set(bundle["items"]) != {"items/" + name for name in assets}:
        raise ValueError("unexpected export contents")
    return bundle_path, bundle["digest"]


def offer(bundle_path, root):
    # X1 installs only JSON data into quarantine. The regression has no executable
    # suite schema. X2 checks the flattened method pack before the target opts in.
    quarantine = root / "quarantine"
    report = x1.import_bundle(bundle_path, quarantine)
    if report["action"] != "imported" or report["replayed"]:
        raise ValueError("expected a fresh, data-only import")
    received = x1.installed_dir(quarantine, "api-revision")
    meta = verifier.load_json(received / "manifest.json")
    pack = root / "offer"
    pack.mkdir()
    files = {}
    for item in x1.load_bundle(bundle_path)["manifest"]["included"]:
        path = received / item["path"]
        (pack / path.name).write_bytes(path.read_bytes())
        files[path.name] = item["sha256"]
    case = verifier.load_json(pack / "case.json")
    verifier.write_json(pack / "manifest.json", {
        "schema": x2.PACK_SCHEMA, "id": meta["id"], "version": 1,
        "source_org": meta["source_org"], "files": files, "source_specials": {},
        "auto_applied_on_import": [], "rules": [
            {"id": case["rule_id"], "default_state": "disabled", "enabled_by": "target_org"}
        ],
    })
    return pack


def trial(pack, target, local_contract):
    plan = x2.plan_import(pack, target.name)
    before = x2.snapshot_state(target)
    applied = x2.apply_import(pack, target, plan)
    if applied["enabled_rules"] or applied["changed"] or x2.snapshot_state(target) != before:
        raise ValueError("rule applied without target opt-in")

    # X2's built-in installer binds release approvals. For revision rules the
    # target explicitly selects its own evaluator and contract instead.
    if verifier.load_json(pack / "contract.json")["requires"] != local_contract:
        return None
    if verifier.load_json(pack / "case.json")["rule_id"] != "revision-mismatch":
        raise ValueError("rule not enabled by target")
    env = {"HOME": str(target), "HARNESS_HOME": str(target / "machine")}
    outcomes = {}
    for variant, code, verdict in (("wrong", 1, "fail"), ("correct", 0, "pass"),
                                   ("missing", 2, "insufficient")):
        proc = subprocess.run([sys.executable, "-I", "-B", HERE / "org_receiver.py", pack, variant],
                              cwd=target, env=env, text=True, stdout=subprocess.PIPE, timeout=60)
        if proc.returncode != code or proc.stdout.strip() != verdict:
            raise ValueError(f"unexpected target verdict for {variant}")
        outcomes[variant + "_exit"] = proc.returncode
    return outcomes


def replay(row):
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        path, digest = export(row, root)
        pack = offer(path, root)
        if verifier.load_json(pack / "case.json") != {k: row[k] for k in FIELDS}:
            raise ValueError("case changed in transit")
        target = root / "target"
        target.mkdir()
        if trial(pack, target, "compatible-range/v1") is not None:
            raise ValueError("incompatible target accepted equality policy")
        results = trial(pack, target, CONTRACT)
        return {**row, "org": {**results, "digest": digest, "default_disabled": True,
                               "incompatible_refused": True}}


if __name__ == "__main__":
    print(json.dumps(replay(verifier.load_json(sys.argv[1])), sort_keys=True))
