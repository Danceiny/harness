#!/usr/bin/env python3
"""V01 (#123): freeze the verifier-side acceptance contract.

The independent verifier owns this file. `freeze` writes `frozen-contract.json` from
`contract.json` together with the signer role, a fixed instant, the reason and the list of
what the contract pins; it refuses to overwrite an existing freeze. `--amend --reason ...
--version vN` keeps the old record in `frozen-contract.<old version>.json` and writes the
new version; v1 cannot be amended (a changed contract is a new version and a new reason).
`check` fails when `contract.json` no longer matches the frozen pin or the record itself
was changed.

Signer and instant are simulated: this is an offline pilot, not a real acceptance sign-off.

Run:
  python3 -B verifier/freeze.py freeze --reason "initial freeze for the offline pilot"
  python3 -B verifier/freeze.py check
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

VERIFIER_DIR = Path(__file__).resolve().parent
IDV_DIR = VERIFIER_DIR.parent
sys.path.insert(0, str(IDV_DIR))

from pilot import digest  # noqa: E402

CONTRACT_PATH = IDV_DIR / "contract.json"
FROZEN_PATH = VERIFIER_DIR / "frozen-contract.json"
SCHEMA = "idv.freeze/v1"
SIGNER_ROLE = "independent verifier"
SIGNER = "simulated-independent-verifier"
FROZEN_AT = "2026-12-23T12:00:00Z"  # fixed instant; never the wall clock


def contract_digest(contract):
    """The pin evaluate() checks: canonical JSON digest of the contract object."""
    return digest(contract)


def file_sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def pins_summary(contract):
    required = contract["required"]
    return {
        "task": contract["task"],
        "expected_quote": required["quote"].get("expected"),
        "severity": {key: required[key]["severity"] for key in ("web", "api", "quote")},
        "sources": {key: required[key]["source"] for key in ("web", "api", "quote")},
        "depends": {key: list(required[key].get("depends", [])) for key in ("web", "api", "quote")},
        "max_age_seconds": contract["max_age_seconds"],
        "offline_budget": dict(contract["offline_budget"]),
    }


def build_record(contract, reason, contract_file_fingerprint=None, supersedes=None):
    version = contract.get("version")
    if not isinstance(version, str) or not version:
        raise SystemExit("contract.json has no version field; a frozen contract needs one")
    record = {
        "schema": SCHEMA,
        "contract_version": version,
        "pin": contract_digest(contract),
        "file_sha256": contract_file_fingerprint,
        "signer_role": SIGNER_ROLE,
        "signer": SIGNER,
        "frozen_at": FROZEN_AT,
        "reason": reason,
        "pins": pins_summary(contract),
        "contract": contract,
    }
    if supersedes is not None:
        record["supersedes"] = supersedes
    return record


def check(contract_path=None, frozen_path=None):
    """Return (ok, message). Never writes anything."""
    contract_path = Path(contract_path or CONTRACT_PATH)
    frozen_path = Path(frozen_path or FROZEN_PATH)
    if not frozen_path.is_file():
        return False, "no frozen record at %s; the contract is not frozen" % frozen_path
    try:
        record = json.loads(frozen_path.read_text())
    except (OSError, ValueError) as error:
        return False, "frozen record is not valid JSON: %s" % error
    if not isinstance(record, dict) or record.get("schema") != SCHEMA:
        return False, "frozen record has an unexpected schema"
    for field in ("contract_version", "pin", "signer_role", "frozen_at", "reason", "pins", "contract"):
        if not record.get(field):
            return False, "frozen record is missing %s" % field
    if record["signer_role"] != SIGNER_ROLE:
        return False, "frozen record signer_role is not the independent verifier"
    frozen_contract = record["contract"]
    if contract_digest(frozen_contract) != record["pin"]:
        return False, "frozen record was modified: its contract copy no longer matches its pin"
    if not contract_path.is_file():
        return False, "contract.json is missing"
    try:
        contract = json.loads(contract_path.read_text())
    except (OSError, ValueError) as error:
        return False, "contract.json is not valid JSON: %s" % error
    if contract_digest(contract) != record["pin"]:
        return False, "contract.json does not match the frozen pin %s" % record["pin"]
    if contract.get("version") != record["contract_version"]:
        return False, "contract.json version %r != frozen %r" % (
            contract.get("version"), record["contract_version"])
    return True, "idv-freeze-ok version=%s pin=%s file_sha256=%s" % (
        record["contract_version"], record["pin"], record["file_sha256"])


def freeze(contract_path, frozen_path, reason, version=None):
    contract_path = Path(contract_path)
    frozen_path = Path(frozen_path)
    contract = json.loads(contract_path.read_text())
    if contract.get("version") != version:
        raise SystemExit("contract.json version %r does not match --version %r"
                         % (contract.get("version"), version))
    if frozen_path.exists():
        raise SystemExit("refusing to overwrite an existing freeze at %s; "
                         "a change needs --amend --reason ... --version vN+1" % frozen_path)
    record = build_record(contract, reason, file_sha256(contract_path))
    frozen_path.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n")
    return record


def amend(contract_path, frozen_path, reason, version):
    contract_path = Path(contract_path)
    frozen_path = Path(frozen_path)
    if not frozen_path.is_file():
        raise SystemExit("nothing to amend: no frozen record at %s" % frozen_path)
    old = json.loads(frozen_path.read_text())
    old_version = old.get("contract_version", "v1")
    if version == old_version:
        raise SystemExit("--version must be a new version, not %s" % version)
    contract = json.loads(contract_path.read_text())
    if contract.get("version") != version:
        raise SystemExit("contract.json version %r does not match --version %r"
                         % (contract.get("version"), version))
    old_keep = frozen_path.with_name("frozen-contract.%s.json" % old_version)
    if not old_keep.exists():
        old_keep.write_text(json.dumps(old, indent=2, sort_keys=True) + "\n")
    record = build_record(contract, reason, file_sha256(contract_path),
                          supersedes={"version": old_version, "pin": old.get("pin")})
    frozen_path.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n")
    return record


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    run = sub.add_parser("freeze", help="write frozen-contract.json; refuses to overwrite")
    run.add_argument("--contract", default=str(CONTRACT_PATH))
    run.add_argument("--out", default=str(FROZEN_PATH))
    run.add_argument("--reason", default="initial freeze for the offline pilot")
    run.add_argument("--version", default=None)
    run.add_argument("--amend", action="store_true")
    check_cmd = sub.add_parser("check", help="verify contract.json against the frozen record")
    check_cmd.add_argument("--contract", default=str(CONTRACT_PATH))
    check_cmd.add_argument("--frozen", default=str(FROZEN_PATH))
    args = parser.parse_args(argv)
    if args.command == "check":
        ok, message = check(args.contract, args.frozen)
        print(message)
        return 0 if ok else 1
    contract = json.loads(Path(args.contract).read_text())
    version = args.version or contract.get("version")
    if args.amend:
        if not args.reason or args.reason == parser.get_default("reason"):
            raise SystemExit("--amend needs an explicit new --reason")
        if not args.version:
            raise SystemExit("--amend needs a new --version (e.g. v2) and a matching contract.json")
        record = amend(args.contract, args.out, args.reason, args.version)
    else:
        record = freeze(args.contract, args.out, args.reason, version)
    print("idv-freeze-written version=%s pin=%s signer=%s at=%s" % (
        record["contract_version"], record["pin"], record["signer"], record["frozen_at"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
