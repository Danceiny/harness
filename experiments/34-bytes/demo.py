#!/usr/bin/env python3
"""A 34-byte marketing plan. Run without arguments, or give one sample file."""

import csv
import sys
import tempfile
from pathlib import Path

MARKERS = ("303c941", "英文草稿", "复用", "四周")
SAMPLE = " ".join(MARKERS)


def old_check(document, sheet):
    """The original two acceptance predicates, with explicit paths."""
    with sheet.open(encoding="utf-8", newline="") as stream:
        rows = list(csv.reader(stream))
    text = document.read_text(encoding="utf-8")
    return (
        len(rows) == 13
        and all(len(row) == 13 and f"H{i}/F{i}" in row[10]
                for i, row in enumerate(rows[1:], 2))
        and all(marker in text for marker in MARKERS)
    )


def replay(text, formula="=H8/F8"):
    """Rebuild a conforming spreadsheet. Only the formula in K8 varies."""
    with tempfile.TemporaryDirectory() as tmp:
        document = Path(tmp) / "plan.txt"
        sheet = Path(tmp) / "experiment.csv"
        document.write_text(text, encoding="utf-8")
        with sheet.open("w", encoding="utf-8", newline="") as stream:
            writer = csv.writer(stream)
            writer.writerow(list("ABCDEFGHIJKLM"))
            for row_number in range(2, 14):
                row = [""] * 13
                row[5], row[7] = 2, 14
                row[10] = formula if row_number == 8 else f"=H{row_number}/F{row_number}"
                writer.writerow(row)
        return old_check(document, sheet)


def demo():
    size = len(SAMPLE.encode("utf-8"))
    if size != 34:
        raise RuntimeError("The specimen changed")
    print(f"The entire plan ({size} UTF-8 bytes)")
    print(SAMPLE)
    print("\nSynthetic sheet, 12 data rows. H8 = 14, F8 = 2.")
    for label, text, formula, expected in [
        ("34 bytes, no posts", SAMPLE, "=H8/F8", True),
        ("Wrong result (0)", SAMPLE, "=0*(H8/F8)", True),
        ("Correct constant (7)", SAMPLE, "7", False),
        ("Changed revision", SAMPLE.replace("303c941", "303c942"), "=H8/F8", False),
        ("Blank document", "", "=H8/F8", False),
    ]:
        accepted = replay(text, formula)
        verdict = "PASS" if accepted else "FAIL"
        print(f"{label:<23} K8 {formula:<11} old check {verdict}")
        if accepted != expected:
            raise RuntimeError(f"Unexpected verdict for {label}")
    print("\nThe check looked for H8/F8. It never calculated 14 / 2.")


def main(args):
    if not args:
        demo()
        return 0
    if len(args) != 1:
        raise ValueError("Usage: demo.py [sample-file]")
    text = Path(args[0]).read_text(encoding="utf-8")
    return 0 if replay(text) else 1


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Exception as error:
        print(f"Demo error: {error}", file=sys.stderr)
        sys.exit(2)
