#!/usr/bin/env python3
"""V06 (#128): hand a claim to a second execution end, which verifies it again.

`export` packs contract, manifest, claim, digests and the exporter's own report; the report
is HISTORY only. `import` checks the package and restores that history: no current verdict,
so the result is `unverified`. `replay` checks the package, re-reads the runtime with the
read-only probe (a fresh process in a fresh temporary directory) and evaluates only those
new observations. The exporter's observations and report never reach the verdict.

The digests inside the package only detect damage. The receiver holds three pins that
travel separately from the package: {"contract": ..., "manifest": ..., "package": ...}.

Executor ids are self-declared labels, and the only kind that can take part here is a
Python process: no agent tool is run, so `cross_tool` is always `unverified`.

  python3 -B handoff.py export --claim C --manifest M --now 1000 --executor end-a --out P
  python3 -B handoff.py import --package P --pins PINS
  python3 -B handoff.py replay --package P --pins PINS --runtime R --now 5000 --executor end-b
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from pilot import CONTRACT, digest, evaluate  # noqa: E402

SCHEMA = "idv.handoff/v1"
KIND = "python-process"
PROBE = Path(__file__).resolve().parent / "verifier" / "probe.py"
# Ends a probe that hangs, and says nothing else: how long one takes is the machine's business.
HANG_SECONDS = 600
PARTS = ("contract", "manifest", "claim", "history")
CLAIM_KEYS = {"schema", "task", "environment", "builder", "targets", "manifest", "observations"}
ROW_KEYS = {"id", "value", "evidence", "at", "source", "environment", "actor", "versions"}
MANIFEST_KEYS = {"schema", "task", "environment", "targets", "pinned_at"}


def _known_fields(claim, manifest):
    """Refuse unknown fields. Free text inside known fields and extra keys inside
    `versions` or `targets` are not inspected and still travel."""
    return (isinstance(claim, dict) and set(claim) <= CLAIM_KEYS
            and isinstance(manifest, dict) and set(manifest) <= MANIFEST_KEYS
            and claim.get("manifest", manifest) == manifest
            and isinstance(claim.get("observations"), list)
            and all(isinstance(row, dict) and set(row) <= ROW_KEYS
                    for row in claim["observations"]))


def _end(executor):
    """An executor id as compared: trimmed, case-folded; empty when blank or not text."""
    return executor.strip().casefold() if isinstance(executor, str) else ""


def export(claim, manifest, contract, now, executor):
    if not _end(executor):
        raise ValueError("the executor id is blank; not exported")
    if not _known_fields(claim, manifest):
        raise ValueError("claim or manifest has unknown or malformed fields; not exported")
    package = {"schema": SCHEMA, "contract": contract, "manifest": manifest, "claim": claim,
               "exporter": {"id": executor, "kind": KIND},
               "history": evaluate(claim, contract, (digest(contract), digest(manifest)),
                                   now, manifest=manifest)}
    package["digests"] = {part: digest(package[part]) for part in PARTS}
    return package


def refusal(package, pins):
    """Why this package must not be used, or None."""
    if (not isinstance(package, dict) or not isinstance(pins, dict)
            or set(package) != {"schema", "exporter", "digests", *PARTS}
            or package["schema"] != SCHEMA
            or not isinstance(package["exporter"], dict)
            or not _end(package["exporter"].get("id"))
            or not isinstance(package["history"], dict)
            or not _known_fields(package["claim"], package["manifest"])):
        return "malformed"
    if package["digests"] != {part: digest(package[part]) for part in PARTS}:
        return "part-digest"
    for name, value in (("contract", package["contract"]), ("manifest", package["manifest"]),
                        ("package", package)):
        if pins.get(name) != digest(value):
            return name + "-pin"
    return None


def observe(runtime, now):
    """Fresh observations from the read-only probe, or None when it cannot be reached."""
    try:
        with tempfile.TemporaryDirectory(prefix="idv-probe-") as scratch:
            out = subprocess.run(
                [sys.executable, "-B", "-I", str(PROBE),
                 "--runtime", Path(runtime).read_text(), "--at", str(now)],
                cwd=scratch, env={"PATH": os.defpath, "HOME": scratch, "HARNESS_HOME": scratch},
                capture_output=True, text=True, timeout=HANG_SECONDS, check=True)
        return json.loads(out.stdout)["observations"]
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def _versions(rows):
    return {row.get("id"): row.get("value") for row in rows if row.get("id") in ("web", "api")}


def replay(package, pins, now, executor=None, runtime=None):
    """A verdict from fresh observations only. Without a second executor: `unverified`."""
    record = {"schema": "idv.replay/v1", "result": "refused", "reason": refusal(package, pins),
              "executors": [], "report": None,
              "cross_tool": {"status": "unverified",
                             "reason": "no agent tool took part; executors are Python processes"}}
    if record["reason"]:
        return record
    claim, exporter = package["claim"], package["exporter"]
    record["executors"].append(dict(exporter, role="exporter"))
    record["history"] = {"result": package["history"].get("result"),
                         "at": package["history"].get("at"), "inherited": False}
    if executor is not None and not _end(executor):
        return dict(record, reason="blank-executor")
    if executor is None or _end(executor) in (_end(exporter["id"]), _end(claim.get("builder"))):
        return dict(record, result="unverified", reason="no-second-executor")
    handed_over = record["history"]["at"]
    if type(handed_over) is int and now < handed_over:
        return dict(record, reason="before-handoff")
    record["executors"].append({"id": executor, "kind": KIND, "role": "receiver"})
    rows = observe(runtime, now) if runtime else None
    report = evaluate(dict(claim, observations=rows or []), package["contract"],
                      (pins["contract"], pins["manifest"]), now, manifest=package["manifest"])
    before, after = _versions(claim["observations"]), _versions(rows or [])
    return dict(record, result=report["result"], report=report,
                reason="probe-unreachable" if rows is None else "fresh-observations",
                version_changes={key: {"at_handoff": before.get(key), "now": after[key]}
                                 for key in after if before.get(key) != after[key]})


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    cmd = sub.add_parser("export")
    for name in ("--claim", "--manifest", "--executor", "--out"):
        cmd.add_argument(name, required=True)
    cmd.add_argument("--now", type=int, required=True)
    for name in ("import", "replay"):
        cmd = sub.add_parser(name)
        cmd.add_argument("--package", required=True)
        cmd.add_argument("--pins", required=True)
        if name == "replay":
            cmd.add_argument("--runtime", required=True)
            cmd.add_argument("--executor", required=True)
            cmd.add_argument("--now", type=int, required=True)
    args = parser.parse_args(argv)

    def load(path):
        return json.loads(Path(path).read_text())

    if args.command == "export":
        package = export(load(args.claim), load(args.manifest), CONTRACT, args.now, args.executor)
        Path(args.out).write_text(json.dumps(package, indent=2, sort_keys=True) + "\n")
        print(digest(package))
        return 0
    try:
        package = load(args.package)
        digest(package)  # NaN and the like have no canonical form
    except ValueError:
        package = None
    if args.command == "import":
        record = replay(package, load(args.pins), 0)
    else:
        record = replay(package, load(args.pins), args.now, args.executor, args.runtime)
    print(json.dumps(record, indent=2, sort_keys=True))
    return 0 if record["result"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
