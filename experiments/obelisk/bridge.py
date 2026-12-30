"""Copy one explicitly selected kept Codex session into a new private Obelisk home."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import uuid


def snapshot(sid):
    session = json.loads(subprocess.check_output(
        ["harness", "session", "show", sid, "--json"]))
    path = Path(session["kept"])
    if (session["id"] != sid or session["agent"] != "codex"
            or path.name != sid + ".jsonl" or not path.is_file() or path.is_symlink()):
        raise ValueError("expected one retained Codex JSONL matching the full session ID")
    data = path.read_bytes()
    ids = []
    for line in data.splitlines():
        record = json.loads(line)
        if record.get("type") == "session_meta":
            ids.append(record["payload"]["id"])
    if ids != [sid]:
        raise ValueError("missing, mixed or mismatched session identity")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("id", type=uuid.UUID)
    parser.add_argument("destination", type=Path, help="new directory for unredacted data")
    args = parser.parse_args()
    data = snapshot(str(args.id))
    dest = args.destination.absolute()
    dest.mkdir(mode=0o700)
    subprocess.run(["obelisk", "trace", "import", "-", "--from", "codex"],
                   env=dict(PATH=os.environ["PATH"], HOME=str(dest)),
                   cwd=dest, input=data, check=True)


if __name__ == "__main__":
    main()
