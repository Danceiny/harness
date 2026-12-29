#!/usr/bin/env python3
"""Install two actual binaries through install.sh with local, checksummed assets.

Run python3 tests/followup-install.py --previous /path/to/older/harness
Use --current to override target/debug/harness. No build, real home, or network.
The test checks CLI and hook responses, not a live agent's visible messages.
"""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def environment(site):
    for name in ("home", "private", "tmp", "bin", "project"):
        (site / name).mkdir(parents=True, exist_ok=True)
    return dict(HOME=str(site / "home"), HARNESS_HOME=str(site / "private"),
                TMPDIR=str(site / "tmp"), HARNESS_APPLICATIONS=str(site / "unavailable"),
                HARNESS_UPDATE="off", PATH=f"{site / 'bin'}:/usr/bin:/bin", LANG="en_US.UTF-8")


def run(site, *args, data=None, project=False):
    proc = subprocess.run(args, env=environment(site), cwd=site / "project" if project else site,
                          input=json.dumps(data) if data is not None else "", timeout=180,
                          text=True, capture_output=True)
    require(proc.returncode == 0, f"{args} exit {proc.returncode}\n{proc.stdout}\n{proc.stderr}")
    return proc.stdout.strip()


def pack(root, label, source):
    site = root / label
    site.mkdir()
    binary = site / "harness"
    shutil.copyfile(source, binary)
    binary.chmod(0o700)
    version = run(site, binary, "version")
    match = re.fullmatch(r"harness (\d+)\.(\d+)\.(\d+)", version)
    require(match, f"Unexpected version {version!r}")
    tag = "v" + version.split()[1]
    sha = digest(binary)
    print(f"{label}: {tag} binary sha256={sha}", flush=True)
    target = {"Darwin": "apple-darwin", "Linux": "unknown-linux-musl"}[platform.system()]
    arch = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64",
            "amd64": "x86_64"}[platform.machine().lower()]
    release = site / tag
    release.mkdir()
    archive = release / f"harness-{tag}-{arch}-{target}.tar.gz"
    with tarfile.open(archive, "w:gz", compresslevel=1) as bundle:
        bundle.add(binary, arcname="harness")
    (release / "SHA256SUMS").write_text(f"{digest(archive)}  {archive.name}\n")
    return dict(tag=tag, numbers=tuple(map(int, match.groups())), sha=sha, url=site.as_uri())


def install(site, package):
    print(f"{site.name}: installing {package['tag']}", flush=True)
    environment(site)
    run(site, "sh", ROOT / "install.sh", "--release", "--version", package["tag"],
        "--url", package["url"], "--dir", site / "install", "--bin", site / "bin",
        "--agents", "codex,claude", "--name", "Grace", "--role", "SRE")
    binary = site / "bin/harness"
    require(binary.resolve() == site / "install/bin/harness", "wrong installed link")
    require(digest(binary) == package["sha"], "installed binary differs from packaged input")
    require(run(site, binary, "version") == "harness " + package["tag"][1:], "version mismatch")
    for name in (".claude/settings.json", ".codex/hooks.json"):
        settings = json.loads((site / "home" / name).read_text())
        require(settings.get("hooks", {}).get("UserPromptSubmit"), f"missing prompt hook in {name}")
    return binary


def exercise(site, package, previous=None):
    environment(site)
    project = site / "project"
    config = project / ".harness/project.toml"
    config.parent.mkdir()
    config.write_text('[project]\nid = "p"\nname = "p"\n')
    engineer = site / "private/engineers/default"
    profile = engineer / "engineer.toml"
    note = engineer / "memory/keep.md"
    settings = site / "home/.claude/settings.json"
    settings.parent.mkdir()
    settings.write_text('{"env":{"MY_EXISTING_SETTING":"preserve"}}')
    (site / "home/.codex").mkdir()
    if previous:
        install(site, previous)
        note.parent.mkdir(exist_ok=True)
        note.write_text("Keep this existing note.\n")
        before = {p: p.read_bytes() for p in (profile, note, config)}
        # Release #265 deliberately raises the old 90-day default to 100.
        # Verify this exact migration and require every other byte to survive.
        before[profile] = before[profile].replace(
            b"\nevidence_days = 90\n", b"\nevidence_days = 100\n", 1
        )
    binary = install(site, package)
    require('name = "Grace"' in profile.read_text(), "engineer identity was lost")
    require(json.loads(settings.read_text())["env"]["MY_EXISTING_SETTING"] == "preserve",
            "existing client setting was lost")
    if previous:
        for path, content in before.items():
            require(content == path.read_bytes(), f"upgrade changed {path.name}")

    def send(op, **fields):
        return json.loads(run(site, binary, "followup", "request", project=True,
                              data=dict(op=op, **fields)))

    items = []
    for index in (1, 2):
        ref = dict(env="test", id=f"issue-{index}", version="v1")
        send("record", **ref, observed=1700000000, detail=f"reason-{index}", evidence=f"E{index}")
        items.append(dict(claim=f"claim-{index}", facts=[ref]))
    route = dict(host="codex", session="A")
    send("bind", **route, task="t", answer="a1", items=items)
    ask = dict(intent="history", position=2, **route)
    answer = send("ask", **ask)
    require(answer["claim"] == "claim-2" and answer["facts"][0]["evidence"] == "E2", answer)
    # Reinstall over active state. Existing bindings must survive across processes.
    install(site, package)
    require(send("ask", **ask) == answer, "reinstall lost the second item")
    require(send("expand", task="t", position=2) == answer, "task index lost the second item")
    output = run(site, binary, "hook", "prompt", "--agent", "codex", project=True,
                 data=dict(session_id="A", prompt="第二项为什么阻塞？", cwd=str(project)))
    require("reason-2" in output and "reason-1" not in output, f"incorrect prompt binding: {output}")
    print(f"PASS {site.name}: installed CLI, settings, state, binding, reinstall and prompt", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--current", type=Path, default=ROOT / "target/debug/harness")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="followup-install-") as tmp:
        root = Path(tmp).resolve()
        previous = pack(root, "previous", args.previous)
        current = pack(root, "current", args.current)
        require(previous["numbers"] < current["numbers"], "supply a strictly older release")
        exercise(root / "fresh", current)
        exercise(root / "upgrade", current, previous)


if __name__ == "__main__":
    main()
