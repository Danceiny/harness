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
