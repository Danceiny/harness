#!/usr/bin/env python3
"""Exercise signed check reuse on two already enrolled harness team hosts.

On each host point VERIFY_TEAM_DIR at its own dedicated acceptance engineer's
team directory (state.json and roster.json). Use a trusted binary built from
the same revision on both hosts. The project-private shared directory must
already exist, support atomic rename and flock, and map both hosts to one uid.
Use a fresh, random 32-character lowercase hex run id (e.g. uuid.uuid4().hex)
and finish within 24 hours. Run the commands sequentially in this order:

    A: python3 scripts/verify-peer.py producer /mnt/test RUN
    B: python3 scripts/verify-peer.py consumer /mnt/test RUN
    A: python3 scripts/verify-peer.py revoke   /mnt/test RUN
    B: python3 scripts/verify-peer.py recheck  /mnt/test RUN

Set VERIFY_BIN to select the binary (default: target/debug/harness). No team
commands, enrollment, network fetches, or edits to the roster are performed.
Each invocation has a private temporary repository and machine home. Only the
two team inputs are linked locally, never copied to the mount. The daily
worker is disabled for this receipt-only probe. Keep the resulting
verify-peer-RUN directory as evidence. A hostname hash distinguishes hosts
operationally; it is not proof of physical hardware identity.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time

PHASES = ("producer", "consumer", "revoke", "recheck")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def run(phase, mount, token, binary, team):
    require(re.fullmatch("[0-9a-f]{32}", token), "expected a 32-digit lowercase hex run id")
    mount, team, binary = (Path(p).resolve(strict=True) for p in (mount, team, binary))
    require(mount.is_dir() and team.is_dir(), "missing mount or team")
    root = mount / ("verify-peer-" + token)
    if phase == "producer":
        root.mkdir(mode=0o700)
    require(root.is_dir() and not root.is_symlink(), "missing or unsafe run directory")
    prior = {}
    for name in PHASES[:PHASES.index(phase)]:
        prior[name] = json.loads((root / (name + ".json")).read_text())
    dest = root / (phase + ".json")
    require(not dest.exists(), "phase already recorded")
    host = digest((token + socket.gethostname()).encode())
    if phase == "consumer":
        require(host != prior["producer"]["host"], "consumer requires a different host")
    if phase in ("revoke", "recheck"):
        source = "producer" if phase == "revoke" else "consumer"
        require(host == prior[source]["host"], "wrong host for this phase")

    with tempfile.TemporaryDirectory(prefix="verify-peer-") as tmp:
        scratch = Path(tmp)
        repo = scratch / "repo"
        (repo / ".harness").mkdir(parents=True)
        home = scratch / "home"
        member = home / "engineers/default/team"
        member.mkdir(parents=True, mode=0o700)
        for name in ("state.json", "roster.json"):
            require((team / name).is_file(), "missing acceptance team input")
            (member / name).symlink_to(team / name)
        env = dict(PATH=os.environ["PATH"], HOME=tmp, HARNESS_HOME=str(home),
                   HARNESS_VERIFY_STORE=str(root), HARNESS_VERIFY_AUDITING="1",
                   GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
                   GIT_TEMPLATE_DIR="", GIT_AUTHOR_DATE="2025-01-01T00:00:00Z",
                   GIT_COMMITTER_DATE="2025-01-01T00:00:00Z")

        def git(*args):
            return subprocess.check_output(["git", *args], cwd=repo, env=env,
                                           timeout=30, text=True).strip()
        git("init", "-q")
        git("remote", "add", "origin", f"https://example.invalid/acceptance/{token}.git")
        (repo / ".harness/project.toml").write_text(
            f'[project]\nid = "probe-{token}"\n[gates]\nverify = "test -s a && test -s b"\n')
        (repo / "a").write_text("one")
        (repo / "b").write_text("two")
        git("add", ".")
        git("-c", "user.name=probe", "-c", "user.email=test@example.invalid",
            "commit", "-qm", "fixture")
        head = git("rev-parse", "HEAD")
        if prior:
            require(head == prior["producer"]["head"], "fixture mismatch")
        if phase in ("consumer", "recheck"):
            (repo / "a").write_text("changed")
        if phase == "revoke":
            # Full execution fails on a. The still-identical b must be revoked too.
            (repo / "a").write_text("")
        args = [binary, "verify"]
        if phase in ("producer", "revoke"):
            args.append("--whole")
        start = time.monotonic()
        result = subprocess.run(args, cwd=repo, env=env, capture_output=True,
                                timeout=90, text=True)
        elapsed = round((time.monotonic() - start) * 1000)
        out = result.stdout + result.stderr
        passed = result.returncode == 0 and "PASS verify" in out
        proofs = list(root.glob("verify-part-v1/*/parts/*/*.json"))
        records = {path.stem: json.loads(json.loads(path.read_text())["body"]) for path in proofs}
        require(all(key == value["input"] for key, value in records.items()), "invalid receipt key")
        report = dict(phase=phase, host=host, head=head, elapsed_ms=elapsed,
                      binary_sha256=digest(binary.read_bytes()), exit=result.returncode,
                      evidence=re.findall(r"\[(E-[a-zA-Z0-9-]+)\]", out))
        if phase == "producer":
            require(passed and len(records) == 2, "two published checks required")
            authors = {v["by"] for v in records.values()}
            require(len(authors) == 1, "inconsistent producer")
            report.update(author=authors.pop(), keys=sorted(records))
        elif phase == "consumer":
            producer = prior["producer"]
            fresh = set(records) - set(producer["keys"])
            require(passed and len(fresh) == 1 and "ran file-1;" in out, "expected one local execution")
            author = records[fresh.pop()]["by"]
            require(author != producer["author"], "distinct authenticated executors required")
            matches = [k for k in producer["keys"] if
                       f'shared file-2: {producer["author"]}:{records[k]["evidence"]}' in out]
            require(matches and "shared file-1:" not in out, "missing remote file-2 attestation")
            report.update(author=author, shared="file-2")
        elif phase == "revoke":
            require(result.returncode != 0 and "FAIL verify" in out and "exit 1" in out,
                    "expected intentional full gate failure")
            revoked = {p.stem for p in root.glob("verify-part-v1/*/parts/*/*.revoked")}
            keys = revoked.intersection(prior["producer"]["keys"])
            require(len(keys) == 1, "expected revocation of the unchanged input")
            report.update(revoked=keys.pop())
        else:
            author = prior["consumer"]["author"]
            require(passed and "ran file-2;" in out and f"shared file-1: {author}:" in out
                    and "shared file-2:" not in out, "revoked check was not rerun independently")
            report.update(reran="file-2")
        with dest.open("x") as output:
            json.dump(report, output, sort_keys=True)
        return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("phase", choices=PHASES)
    parser.add_argument("mount", type=Path)
    parser.add_argument("token")
    args = parser.parse_args()
    if not os.environ.get("VERIFY_TEAM_DIR"):
        parser.error("set VERIFY_TEAM_DIR to an enrolled acceptance engineer's team directory")
    executable = os.environ.get("VERIFY_BIN", Path(__file__).resolve().parents[1] / "target/debug/harness")
    print(json.dumps(run(args.phase, args.mount, args.token, executable, os.environ["VERIFY_TEAM_DIR"])))
