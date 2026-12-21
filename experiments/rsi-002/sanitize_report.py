#!/usr/bin/env python3
"""Copy a `harness rsi compare` report.json into experiments/rsi-002/results/ with the machine's
absolute paths replaced by <home> and <scratch>, so the committed report ships no machine path.

Usage: python3 experiments/rsi-002/sanitize_report.py <report.json> <out.json>
Standard library only.
"""
import json
import os
import re
import sys
from pathlib import Path


def sanitize_text(text: str, home: str) -> str:
    if home:
        text = text.replace(home, "<home>")
    # Temporary directories: /private/var/folders/.../T/<dir> or /tmp/<dir> (and their /private
    # spellings) become <scratch>/<dir>; the run directory stays visible as runs/<id>.
    text = re.sub(r"/private/var/folders/[^\s\"']+/T/", "<scratch>/", text)
    text = re.sub(r"/var/folders/[^\s\"']+/T/", "<scratch>/", text)
    text = re.sub(r"(?<![\w<>])/private/tmp/", "<scratch>/", text)
    text = re.sub(r"(?<![\w<>])/tmp/", "<scratch>/", text)
    return text


def sanitize(value, home: str):
    if isinstance(value, str):
        return sanitize_text(value, home)
    if isinstance(value, list):
        return [sanitize(item, home) for item in value]
    if isinstance(value, dict):
        return {key: sanitize(item, home) for key, item in value.items()}
    return value


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 64
    source, target = Path(sys.argv[1]), Path(sys.argv[2])
    report = json.loads(source.read_text(encoding="utf-8"))
    home = os.environ.get("HOME", "")
    clean = sanitize(report, home)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(clean, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    # Refuse the output if any home or user path survives.
    leftover = re.findall(r"/(?:Users|home)/[A-Za-z0-9._-]+/", target.read_text(encoding="utf-8"))
    if leftover:
        print("sanitize: absolute paths remain: " + ", ".join(sorted(set(leftover))), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
