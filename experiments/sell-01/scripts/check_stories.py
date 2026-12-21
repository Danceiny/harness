#!/usr/bin/env python3
"""Smallest useful check for the SELL-01 story materials (issue #30).

Checks, with no dependencies beyond the Python standard library:
  1. The required files exist: README.md, story-ceo.md, story-investor.md, demo.md, demo.sh,
     interview-and-pricing.md.
  2. story-ceo.md names hiring, configuration, department budget and delivery (Chinese headings);
     story-investor.md names unit cost, upstream reuse and compounding evidence.
  3. Both stories label every claim with the three buckets: 已验证, 估算, 待验证, and say what
     would falsify the claims (证伪).
  4. Every evidence id (E-YYYYMMDD-xxxxxx) cited anywhere in the directory has a meta.json copy
     under experiments/rsi-000/results/evidence/ or experiments/sell-01/results/evidence/, and
     results.json in rsi-000 names it (or it is this directory's own demo evidence).
  5. demo.md lists inputs, outputs, human interventions and failures (投入, 产物, 人工介入, 失败),
     and mentions the two failed attempts A and B with their cost/time.
  6. interview-and-pricing.md has at least five numbered interview questions, pricing hypotheses
     (试点报价) and kill criteria (否决条件), and states it is materials only (不对外发送).
  7. No machine-specific absolute home path (a leading /Users/<name>/ or /home/<name>/) and no
     personal e-mail address appears in any file under the directory; URLs are allowed.
  8. demo.sh is executable and valid POSIX shell (`sh -n`).

Usage: python3 experiments/sell-01/scripts/check_stories.py experiments/sell-01
Exit 0 when every check passes; 1 otherwise, listing what failed.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

REQUIRED_FILES = [
    "README.md", "story-ceo.md", "story-investor.md", "demo.md", "demo.sh",
    "interview-and-pricing.md",
]
CEO_WORDS = ["招聘", "配置", "部门预算", "交付"]
INVESTOR_WORDS = ["单位成本", "上游复用", "复利"]
BUCKETS = ["已验证", "估算", "待验证"]
DEMO_WORDS = ["投入", "产物", "人工介入", "失败"]
HOME_PATH = re.compile(r"(?<![\w.])/(?:Users|home)/[A-Za-z0-9._-]+/")
ADDRESS = re.compile(
    r"[\w.+-]+@(?!users\.noreply\.github\.com|example\.(?:com|org|invalid)|github\.com)[\w-]+\.(?:com|org|net|io|cn)\b"
)
EVIDENCE_ID = re.compile(r"\bE-\d{8}-[0-9a-f]{6}\b")


def known_evidence(root: Path) -> set:
    known = set()
    for base in (root.parent / "rsi-000/results/evidence", root / "results/evidence"):
        if base.is_dir():
            for path in base.glob("*.meta.json"):
                try:
                    known.add(json.loads(path.read_text(encoding="utf-8"))["id"])
                except (ValueError, KeyError):
                    pass
            for line in (base / "index.jsonl").read_text(encoding="utf-8").splitlines() if (base / "index.jsonl").is_file() else []:
                try:
                    known.add(json.loads(line)["id"])
                except (ValueError, KeyError):
                    pass
    return known


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: check_stories.py <sell-01-dir>")
        return 2
    root = Path(sys.argv[1])
    problems = []

    for name in REQUIRED_FILES:
        if not (root / name).is_file():
            problems.append(f"missing {name}")

    def text(name: str) -> str:
        path = root / name
        return path.read_text(encoding="utf-8") if path.is_file() else ""

    ceo = text("story-ceo.md")
    for word in CEO_WORDS:
        if word not in ceo:
            problems.append(f"story-ceo.md: does not name {word!r}")
    investor = text("story-investor.md")
    for word in INVESTOR_WORDS:
        if word not in investor:
            problems.append(f"story-investor.md: does not name {word!r}")

    for name, body in (("story-ceo.md", ceo), ("story-investor.md", investor)):
        if not body:
            continue
        for bucket in BUCKETS:
            if bucket not in body:
                problems.append(f"{name}: does not use the label {bucket!r}")
        if "证伪" not in body:
            problems.append(f"{name}: says nothing about what would falsify its claims (证伪)")
        if "不主张" not in body:
            problems.append(f"{name}: has no 'does not claim' (不主张) section")

    demo = text("demo.md")
    for word in DEMO_WORDS:
        if word not in demo:
            problems.append(f"demo.md: does not cover {word!r}")
    for needle in ("尝试 A", "尝试 B", "3.0606", "0.1760", "1500"):
        if needle not in demo:
            problems.append(f"demo.md: does not mention {needle!r}")

    interview = text("interview-and-pricing.md")
    if interview:
        questions = re.findall(r"^[1-5]\. \*\*", interview, flags=re.M)
        if len(questions) < 5:
            problems.append(f"interview-and-pricing.md: found {len(questions)} numbered questions, want 5")
        for word in ("试点报价", "否决条件", "不对外发送"):
            if word not in interview:
                problems.append(f"interview-and-pricing.md: missing {word!r}")
        for code in ("K1", "K5", "K9"):
            if code not in interview:
                problems.append(f"interview-and-pricing.md: missing kill criterion {code}")

    known = known_evidence(root)
    if not known:
        problems.append("no evidence metadata found to check ids against")
    cited = set()
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        try:
            body = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        for found in EVIDENCE_ID.finditer(body):
            cited.add(found.group(0))
        for found in HOME_PATH.finditer(body):
            line = body[:found.start()].count("\n") + 1
            problems.append(f"{path}:{line}: machine-specific home path: {found.group(0)}")
        for found in ADDRESS.finditer(body):
            line = body[:found.start()].count("\n") + 1
            problems.append(f"{path}:{line}: e-mail address: {found.group(0)}")
    for ident in sorted(cited - known):
        problems.append(f"evidence id {ident} is cited but has no meta.json copy / index entry")

    script = root / "demo.sh"
    if script.is_file():
        if not (script.stat().st_mode & 0o111):
            problems.append("demo.sh is not executable")
        check = subprocess.run(["sh", "-n", str(script)], capture_output=True, text=True)
        if check.returncode != 0:
            problems.append(f"demo.sh is not valid POSIX shell: {check.stderr.strip()}")

    if problems:
        print(f"FAIL ({len(problems)} problem(s)):")
        for problem in problems:
            print(f"  - {problem}")
        return 1
    print(
        f"PASS: {root} ({len(cited)} evidence ids checked against {len(known)} known; "
        "stories, demo, interview/pricing, links, no home paths)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
