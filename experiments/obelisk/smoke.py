"""Run with harness and Obelisk on PATH, using only generated input."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid


def fixture(home, sid, words):
    folder = home / ".codex/sessions/2026/12/02"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = "2026-12-02T08:00:00Z"
    records = [
        ("session_meta", dict(id=sid, timestamp=stamp, cwd=str(home), source="cli")),
        ("response_item", dict(type="message", role="user",
                               content=[dict(type="input_text", text=words)])),
        ("response_item", dict(type="message", role="assistant",
                               content=[dict(type="output_text", text="Synthetic reply")])),
    ]
    path = folder / f"rollout-2026-12-02T08-00-00-{sid}.jsonl"
    path.write_text("".join(json.dumps(dict(timestamp=stamp, type=k, payload=v)) + "\n"
                            for k, v in records))
    return path


with tempfile.TemporaryDirectory() as temp:
    home = Path(temp)
    env = dict(PATH=os.environ["PATH"], HOME=temp, HARNESS_HOME=str(home / ".harness"))
    sid = str(uuid.uuid4())
    source = fixture(home, sid, "Synthetic needle")
    fixture(home, str(uuid.uuid4()), "Excluded sibling")

    def run(*args):
        return subprocess.check_output(args, cwd=home, env=env, text=True)

    run("harness", "session", "import", "--agent", "codex", "--json")
    source.unlink()
    dest = home / "private"
    bridge = (sys.executable, str(Path(__file__).with_name("bridge.py").resolve()), sid, dest)
    receipt = json.loads(run(*bridge))
    expected = "codex:" + sid
    if receipt["importedSessions"] != [expected] or not Path(receipt["db"]).resolve().is_relative_to(dest.resolve()):
        raise RuntimeError("unexpected import destination or selection")

    kept = Path(json.loads(run("harness", "session", "show", sid, "--json"))["kept"])
    with kept.open("a") as stream:
        stream.write(json.dumps(dict(type="session_meta", payload=dict(id=str(uuid.uuid4())))) + "\n")
    rejected = home / "rejected"
    result = subprocess.run([*bridge[:-1], rejected], cwd=home, env=env, capture_output=True)
    if not result.returncode or b"mixed" not in result.stderr or rejected.exists():
        raise RuntimeError("mixed transcript was not rejected before import")
    kept.unlink()
    env = dict(PATH=env["PATH"], HOME=str(dest))
    session = json.loads(run("obelisk", "trace", "export", "--all", "--format", "usf"))["session"]
    messages = [(item["type"], item["content"]) for turn in session["turns"] for item in turn["items"]]
    if session["usf"] != 1 or session["id"] != expected or messages != [
        ("user", "Synthetic needle"), ("assistant", "Synthetic reply")
    ] or "Excluded sibling" in json.dumps(session):
        raise RuntimeError("unexpected USF readback")
    print("PASS: retained copy, single-session USF readback without source, mixed input rejected")

    # A USF export alone never enables recall. Exercise the actual task CLI.
    usf = home / "one.json"
    usf.write_text(json.dumps({"session": session}))
    env = dict(PATH=os.environ["PATH"], HOME=temp, HARNESS_HOME=str(home / ".harness"))
    repo = home / "project"
    other = home / "other"

    def cli(*args, cwd=repo, fail=False, extra=None):
        result = subprocess.run(["harness", *args], cwd=cwd, env={**env, **(extra or {})},
                                text=True, capture_output=True, timeout=60)
        if (result.returncode != 0) != fail:
            raise RuntimeError(f"{args}: {result.returncode} {result.stderr} {result.stdout}")
        return result.stdout

    for folder in [repo, other]:
        folder.mkdir()
        run("git", "init", "-q", str(folder))
        (folder / ".harness").mkdir()
        (folder / ".harness/project.toml").write_text('[project]\nid = "same-name"\n')

    recall = ("session", "recall")
    preview = cli(*recall, "--usf", usf)
    if "Synthetic needle" not in preview or "Synthetic reply" in preview:
        raise RuntimeError("preview must show only the user excerpt")
    selection = preview.split()[1]
    if cli(*recall).strip():
        raise RuntimeError("preview caused a write")
    grant = (*recall, "--usf", usf, "--allow", selection)
    cli(*grant, cwd=other, fail=True)
    cli(*grant, extra={"HARNESS_DELEGATED": "1"}, fail=True)
    cli(*grant)
    cli(*grant)
    if cli(*recall).count(selection) != 1:
        raise RuntimeError("duplicate selection")
    usf.unlink()

    def task(title, expected, cwd=repo):
        output = cli("task", "new", title, "--goal", "Test local recall", "--no-focus",
                     "--due", "1h", "--dod", "Check output", cwd=cwd)
        if ("Synthetic needle" in output) != expected or (selection in output) != expected:
            raise RuntimeError(f"wrong recall for {title}: {output}")

    task("Needle investigation", True)
    features = json.loads(cli("doctor", "--features"))
    if not features["obelisk_task_recall"]:
        raise RuntimeError("recall missing from feature status")
    env["HARNESS_DISTILL"] = "off"
    task("Needle paused", False)
    del env["HARNESS_DISTILL"]
    task("Needle in other repository", False, other)
    task("Unrelated checkout", False)
    if selection not in cli(*recall, "--search", "needle"):
        raise RuntimeError("manual search did not find the excerpt")
    index, = list((home / ".harness").glob("engineers/*/obelisk-recall/*.json"))
    if index.stat().st_mode & 0o077:
        raise RuntimeError("recall index is readable by others")
    original = index.read_bytes()
    if b"Synthetic reply" in original or b"Excluded sibling" in original:
        raise RuntimeError("unexpected content retained")
    index.write_text("invalid")
    task("Needle corrupted", False)
    index.write_bytes(original)
    cli(*recall, "--drop", selection)
    task("Needle after revocation", False)
    print("PASS: preview, delegated refusal, scoped grant, automatic recall, corruption fallback and revocation")

    # Discovery must not execute an optional tool supplied by the checkout.
    tool = home / "layerfs"
    marker = home / "invoked"
    tool.write_text('#!/bin/sh\ntouch "$HOME/invoked"\n')
    tool.chmod(0o700)
    report = subprocess.run(["harness", "doctor"], cwd=repo, text=True, capture_output=True,
                            env={**env, "PATH": str(home) + os.pathsep + env["PATH"]}, timeout=60)
    if "LayerFS CLI found" not in report.stdout or marker.exists():
        raise RuntimeError("LayerFS presence probe failed or executed a binary")
    print("PASS: LayerFS detected without execution")
