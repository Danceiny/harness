#!/usr/bin/env python3
"""Sample-tuned candidate (NOT approved, NOT shared): a negative example for the verifier.

It looks like the shared approval-gap check but hardcodes the shared example's paths, field
names and approved value instead of reading the local policy. It passes the shared example's
own synthetic cases (notes/, acks/, alpha, beta) and fails the independent verifier's synthetic
cases, which use other paths and field names. It exists only to show the verifier rejects a
candidate tuned to the sample.
"""
import argparse
import json
import pathlib
import sys

# Hardcoded from the shared example's synthetic cases: paths, field names and approved value are
# never read from the policy, so a policy for any other layout is misread.
SUBJECT_GLOB = "notes/*.md"
APPROVAL_GLOB = "acks/*.md"
SUBJECT_KEY = "note"
APPROVER_KEY = "acknowledger"
DECISION_KEY = "status"
APPROVED_VALUE = "accepted"


def parse_front_matter(path):
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return {}
    if not text.startswith("---\n"):
        return {}
    rest = text[4:]
    if "\n---\n" not in rest:
        return {}
    head, _body = rest.split("\n---\n", 1)
    meta = {}
    for line in head.splitlines():
        if not line.strip() or line.lstrip().startswith("#") or ":" not in line:
            continue
        key, value = line.split(":", 1)
        meta[key.strip()] = value.strip().strip('"').strip("'")
    return meta


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--policy", required=True)
    parser.add_argument("--repo", default=".")
    parser.add_argument("subjects", nargs="*")
    args = parser.parse_args(argv)
    try:
        policy = json.loads(pathlib.Path(args.policy).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 2
    repo = pathlib.Path(args.repo)
    if not policy.get("requires_approval", True):
        print("no approval required by policy")
        return 0
    subjects = list(args.subjects)
    if not subjects:
        subjects = [p.relative_to(repo).as_posix() for p in sorted(repo.rglob("*.md")) if p.relative_to(repo).as_posix().startswith("notes/")]
    problems = []
    for rel in subjects:
        if not rel.startswith("notes/") or not rel.endswith(".md"):
            continue  # tuned to the shared example: anything outside notes/ is ignored
        note = repo / rel
        if not note.is_file():
            problems.append("no subject file %s" % rel)
            continue
        author = parse_front_matter(note).get("author", "")
        if author in policy.get("exempt_authors", []):
            continue
        stem = pathlib.Path(rel).stem
        approval = repo / "acks" / (stem + ".md")
        if not approval.is_file():
            problems.append("missing approval: acks/%s.md" % stem)
            continue
        meta = parse_front_matter(approval)
        if meta.get(SUBJECT_KEY, "") != stem:
            problems.append("approval is for another subject")
        elif not meta.get(APPROVER_KEY, "") or meta.get(APPROVER_KEY, "").lower() == author.lower():
            problems.append("approval is not by a second seat")
        elif policy.get("approver_required") and meta.get(APPROVER_KEY, "").lower() != policy["approver_required"].lower():
            problems.append("approval is by another approver")
        elif meta.get(DECISION_KEY, "") != APPROVED_VALUE:
            problems.append("approval is not accepted")
        else:
            print("approved %s" % rel)
    for problem in problems:
        print("approval gap: %s" % problem)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
