#!/usr/bin/env python3
"""Check the ORG-01 sample task's deliverable against the task's "Done means".

Usage: python3 experiments/org-01/sample-task/assert_out.py [out/APPROVAL.md]

Exit 0 only when every criterion holds. Standard library only.
"""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main(argv):
    target = Path(argv[1]) if len(argv) > 1 else HERE / "out" / "APPROVAL.md"
    if not target.is_file():
        print(f"FAIL missing {target}")
        return 1
    text = target.read_text(encoding="utf-8")
    checks = []
    def check(name, ok, detail=""):
        checks.append((name, ok, detail))
    check("file exists and is non-empty", len(text.strip()) > 200, f"{len(text)} chars")
    heads = [line for line in text.splitlines() if line.startswith("#")]
    check("has at least 5 headings (points 1-5)", len(heads) >= 5, f"{len(heads)} headings")
    check("names the approver: repository owner", bool(re.search(r"repository owner", text, re.I)))
    check("names the reviewer seat `reviewer`", "`reviewer`" in text or re.search(r"\breviewer\b", text))
    check("says approved: false", bool(re.search(r"approved`?\s*[:=]?\s*`?false", text)) or '"approved": false' in text)
    check("says in_force: false", bool(re.search(r"in_force`?\s*[:=]?\s*`?false", text)) or '"in_force": false' in text)
    check("says nothing takes effect without approval", bool(re.search(r"without (the )?approval|takes effect", text, re.I)))
    check("mentions the open questions / unanswered path", bool(re.search(r"open question", text, re.I)))
    check("mentions the pack structure check", bool(re.search(r"manifest", text, re.I)) and bool(re.search(r"bindings", text, re.I)))
    check("no absolute machine paths", not re.search(r"(?<![\w.])/(?:Users|home)/[A-Za-z0-9._-]+/", text))
    failed = [c for c in checks if not c[1]]
    for name, ok, detail in checks:
        print(("PASS " if ok else "FAIL ") + name + (f" ({detail})" if detail else ""))
    print(f"{len(checks) - len(failed)}/{len(checks)} passed")
    return 0 if not failed else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
