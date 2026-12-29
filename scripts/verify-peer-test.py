#!/usr/bin/env python3
"""Offline CLI test with ephemeral keys and simulated hostnames.

Run python3 scripts/verify-peer-test.py with cryptography >= 40 and an
existing target/debug/harness binary (or set VERIFY_BIN). This checks the
protocol locally. It does not certify a two-machine deployment.
"""
import json
import os
from pathlib import Path
import runpy
import tempfile
import time
from unittest.mock import patch
import uuid

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey

HERE = Path(__file__).resolve().parent
probe = runpy.run_path(str(HERE / "verify-peer.py"))
binary = os.environ.get("VERIFY_BIN", HERE.parent / "target/debug/harness")


def fixture(root):
    members, keys = [], []
    for name in ("ada", "bob"):
        sign, link = Ed25519PrivateKey.generate(), X25519PrivateKey.generate()
        members.append(dict(name=name, sign=sign.public_key().public_bytes_raw().hex(),
                            link=link.public_key().public_bytes_raw().hex(), addr="", org="test"))
        keys.append((sign, link))
    body = json.dumps(dict(team="offline", owner="ada", version=1, members=members,
                           expires=int(time.time())+600))
    roster = dict(body=body, sig=keys[0][0].sign(b"harness-team-1\0roster\0" + body.encode()).hex())
    for member, (sign, link) in zip(members, keys):
        state = dict(team="offline", name=member["name"], owner=members[0]["sign"], org="test",
                     keys=dict(sign=sign.private_bytes_raw().hex(), sign_public=member["sign"],
                               link=link.private_bytes_raw().hex(), link_public=member["link"]))
        team = root / member["name"]
        team.mkdir(mode=0o700)
        (team / "state.json").write_text(json.dumps(state))
        (team / "roster.json").write_text(json.dumps(roster))


def test():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        fixture(root)
        before = {p: p.read_bytes() for p in root.glob("*/*.json")}
        store = root / "mount"
        store.mkdir()
        token = uuid.uuid4().hex
        for phase, name in zip(probe["PHASES"], ("ada", "bob", "ada", "bob")):
            with patch("socket.gethostname", return_value=name):
                result = probe["run"](phase, store, token, binary, root / name)
                print("simulated", result["phase"], "ok")
                if phase == "producer":
                    try:
                        probe["run"]("consumer", store, token, binary, root / "bob")
                    except ValueError as error:
                        assert "different host" in str(error)
                    else:
                        raise AssertionError("same-host consumption accepted")
        assert before == {p: p.read_bytes() for p in root.glob("*/*.json")}


if __name__ == "__main__":
    test()
