#!/usr/bin/env python3
"""Synthetic org-home fixtures for ORG-X1 (issue #159): the source organization's pack source and
the non-asset files an export must exclude. No binary needed; standard library only.

Used by `pilot.py` (with the real harness binary adding the runtime store) and by
`tests/test_org_x1.py` (which builds an org home from fixtures alone).
"""
import json
import pathlib
import shutil

HERE = pathlib.Path(__file__).resolve().parent
FIXTURES = HERE / "fixtures"
ORG = "starling-press"
PACK_ID = "starling-release-second-review"
PACK_VERSION = "1.0.0"
NOW = "2026-12-25T10:00:00Z"


def sha256_bytes(data):
    import hashlib
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    return sha256_bytes(pathlib.Path(path).read_bytes())


def write_pack_source(pack_dir, pack_id=PACK_ID, version=PACK_VERSION, issued_at=NOW):
    """Copy `fixtures/pack` to `pack_dir` and write the approval record and pack.json with
    digests computed from the copied files."""
    pack_dir = pathlib.Path(pack_dir)
    if pack_dir.exists():
        shutil.rmtree(pack_dir)
    shutil.copytree(FIXTURES / "pack", pack_dir)
    approval = json.loads((FIXTURES / "approval.json").read_text(encoding="utf-8"))
    approval["items"] = {rel: sha256_file(pack_dir / rel) for rel in approval["approved"]}
    (pack_dir / "approval.json").write_text(json.dumps(approval, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    meta = {
        "id": pack_id,
        "version": version,
        "source_org": ORG,
        "conditions": {
            "applies_when": "a repository publishes release notes under releases/** and keeps review records under reviews/**",
            "requires": ["posix sh", "git working tree (for the publish gate)"],
            "does_not_apply_when": "the repository has no second seat other than the note author",
            "transferable": True,
        },
        "maintainer": {"name": "maren", "role": "release owner", "org": ORG, "contact": "maren@example.invalid"},
        "revocation": {
            "method": "remove the release-second-review Definition-of-Done item and the publish gate, delete scripts/review-check.sh, and have the repository owner accept the loosened contract",
            "requires_human": True,
            "restores": "a release note can be published without a second-seat review again",
        },
        "issued_at": issued_at,
        "approval": approval,
    }
    (pack_dir / "pack.json").write_text(json.dumps(meta, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return meta


def copy_non_assets(home):
    """The synthetic files that are not reusable acceptance assets: customers, credentials,
    grants, old verdicts, raw logs, private docs."""
    home = pathlib.Path(home)
    for name in ("customers", "credentials", "authorizations", "results", "verdicts", "raw", "docs"):
        shutil.copytree(FIXTURES / "org" / name, home / name, dirs_exist_ok=True)


def make_org_home(root, pack_id=PACK_ID, version=PACK_VERSION, issued_at=NOW):
    """A complete synthetic org home without the binary: the pack source, the non-asset files, and
    a small runtime store with the same shapes the real home has (auth.json with a grant, evidence
    output.log, machine.toml, a lock file, a task verdict). Returns (home, pack_meta)."""
    home = pathlib.Path(root)
    home.mkdir(parents=True, exist_ok=True)
    meta = write_pack_source(home / "org-pack", pack_id=pack_id, version=version, issued_at=issued_at)
    copy_non_assets(home)
    (home / "machine.toml").write_text('default = "mira"\n', encoding="utf-8")
    eng = home / "engineers" / "mira"
    (eng / "evidence" / "starling-notes" / "2026-12-25" / "E-20261225-000001").mkdir(parents=True, exist_ok=True)
    (eng / "evidence" / "starling-notes" / "2026-12-25" / "E-20261225-000001" / "output.log").write_text(
        "raw log line: customer C-1042 asked about 1.5.0\n", encoding="utf-8"
    )
    (eng / "evidence" / "starling-notes" / "2026-12-25" / "E-20261225-000001" / "meta.json").write_text(
        json.dumps({"id": "E-20261225-000001", "exit_code": 0}, indent=2) + "\n", encoding="utf-8"
    )
    (eng / "auth.json").write_text(
        json.dumps(
            {
                "requests": {"R-20261225-000001": {"id": "R-20261225-000001", "state": "approved", "scope": "orgx1-reuse"}},
                "streaks": {},
                "grants": [{"id": "G-1", "scope": "publish", "note": "release notes", "granted_by": "maren"}],
                "agents": [],
            },
            indent=2,
            sort_keys=True,
        )
        + "\n",
        encoding="utf-8",
    )
    (eng / "policy.toml").write_text("# engineer policy\n", encoding="utf-8")
    (eng / "auth.json.lock").write_text("", encoding="utf-8")
    (eng / "tasks").mkdir(exist_ok=True)
    (eng / "tasks" / "T-starling-notes-20261225-publish-release-1-5-0").mkdir(exist_ok=True)
    (eng / "tasks" / "T-starling-notes-20261225-publish-release-1-5-0" / "task.json").write_text(
        json.dumps({"id": "T-starling-notes-20261225-publish-release-1-5-0", "state": "done", "summary": "published"}, indent=2) + "\n",
        encoding="utf-8",
    )
    return home, meta
