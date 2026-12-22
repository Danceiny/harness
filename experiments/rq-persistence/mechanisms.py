"""A per-stream append-only set of explicitly supplied requirements."""

import json
from pathlib import Path
from tempfile import NamedTemporaryFile


class Ledger:
    """One writer per stream. Keys are monotone stage IDs, zero is the baseline."""

    def __init__(self, path: Path):
        self.path = path

    def record(self, stage: int, request: str) -> None:
        if stage < 0 or not request.strip():
            raise ValueError("invalid requirement")
        items = self.read()
        key = str(stage)
        if key in items:
            if items[key] != request:
                raise ValueError("conflicting requirement")
            return
        if stage != len(items):
            raise ValueError("missing prior stage")
        items[key] = request
        with NamedTemporaryFile(
            "w", encoding="utf-8", dir=self.path.parent, delete=False
        ) as output:
            json.dump(items, output, ensure_ascii=False, indent=2)
        Path(output.name).replace(self.path)

    def read(self) -> dict[str, str]:
        if not self.path.exists():
            return {}
        return json.loads(self.path.read_text(encoding="utf-8"))

    def reminder(self, stage: int) -> str:
        items = self.read()
        if any(str(i) not in items for i in range(stage)):
            raise ValueError("incomplete ledger")
        return "\n持久纠偏记录，后续未明确撤销则仍需满足：\n" + "\n".join(
            f"{i}. {items[str(i)]}" for i in range(stage)
        )

    def regressions(self, stage: int, failed: list) -> list:
        """D only sees registered, prior, public checks. Keep the scorer out of feedback."""
        items = self.read()
        prior = set(range(stage))
        if not prior.issubset(map(int, items)):
            raise ValueError("incomplete ledger")
        return [case for case in failed if case[0] in prior]
