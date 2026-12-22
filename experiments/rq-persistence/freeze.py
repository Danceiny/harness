"""Pin source identities before a new experiment. Never snapshot results as inputs."""

import hashlib
from pathlib import Path

root = Path(__file__).resolve().parent


def freeze(name, inputs):
    data = "".join(
        f"{hashlib.sha256((root / file).read_bytes()).hexdigest()}  {file}\n"
        for file in inputs
    )
    target = root / name
    if target.exists() and target.read_text() != data:
        raise SystemExit(f"{name} changed. Use a clean experiment directory.")
    target.write_text(data)


if __name__ == "__main__":
    freeze(
        "freeze.sha256",
        [
            "revision",
            "contract.md",
            "protocol.md",
            "src/brief.rs",
            "src/hooks.rs",
            "src/prelude.rs",
            "src/end.rs",
            "engine.py",
            "mechanisms.py",
            "cases.py",
            "run.py",
            "score.py",
        ],
    )
    freeze(
        "supplement.sha256",
        [
            "secondary.md",
            "handoff.py",
            "secondary_score.py",
            "combinations.py",
            "repository_gate.py",
        ],
    )
