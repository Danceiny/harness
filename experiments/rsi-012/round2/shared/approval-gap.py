#!/usr/bin/env python3
"""approval-gap check (shared candidate cand_rsi012_approval_gap, version 2).

Abstract hypothesis: a change that the local policy requires to be approved is refused before
it is published when the approvals the policy requires are missing, given by the author, not
approved, by someone the policy does not accept, or for another subject. Every
organization-specific detail comes from the local policy file; nothing here names an
organization, a seat, a product, a path or a correction.

Version 2 reads two policy schemas:

  harness.approval-gap.policy/v1  exactly as version 1: one approval record per subject, found by
                                  its file stem (<approval dir>/<subject stem>.md).
  harness.approval-gap.policy/v2  every record under approval_glob whose subject field names the
                                  subject counts, one approver per record, and the policy can ask
                                  for more than one approval:
                                    approvals_required  how many distinct approvers (default 1)
                                    required_approvers  named approvers who must each approve
                                    required_roles      roles that must each be held by a different
                                                        approver (one seat fills one role)
                                    roles               approver -> roles, from the local policy
                                                        (a record cannot grant its signer a role)

Usage: python3 approval-gap.py --policy POLICY.json [--repo DIR] [SUBJECT ...]

SUBJECT is a repo-relative path under the policy's subject_glob. With no SUBJECT every file
matching subject_glob is checked (sweep).

Exit codes: 0 every subject in scope has the approvals the policy requires (or the policy
requires none, or nothing is in scope); 1 an approval gap was found; 2 the policy, the
arguments or the repository are invalid.
"""
import argparse
import fnmatch
import itertools
import json
import pathlib
import sys

SCHEMA = "harness.approval-gap.policy/v1"
SCHEMA_V2 = "harness.approval-gap.policy/v2"
SCHEMAS = (SCHEMA, SCHEMA_V2)


class PolicyError(Exception):
    pass


def parse_front_matter(path):
    """The `key: value` lines between the first two `---` lines of a Markdown file."""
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


def load_policy(path):
    try:
        doc = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise PolicyError("cannot read policy %s: %s" % (path, exc))
    if not isinstance(doc, dict) or doc.get("schema") not in SCHEMAS:
        raise PolicyError("policy must be a JSON object with schema %r or %r" % SCHEMAS)
    if not isinstance(doc.get("requires_approval"), bool):
        raise PolicyError("policy.requires_approval must be true or false")
    if not doc["requires_approval"]:
        return doc
    for key in ("subject_glob", "approval_glob", "subject_key", "approver_key", "decision_key", "approved_value"):
        if not isinstance(doc.get(key), str) or not doc[key].strip():
            raise PolicyError("policy.%s must be a non-empty string" % key)
    exempt = doc.get("exempt_authors", [])
    if not isinstance(exempt, list) or not all(isinstance(a, str) for a in exempt):
        raise PolicyError("policy.exempt_authors must be a list of strings")
    if not isinstance(doc.get("approver_required", ""), str):
        raise PolicyError("policy.approver_required must be a string (empty: any seat other than the author)")
    if doc["schema"] == SCHEMA_V2:
        load_v2_fields(doc)
    return doc


def load_v2_fields(doc):
    """Validate (and default) the version-2 fields in place."""
    count = doc.setdefault("approvals_required", 1)
    if not isinstance(count, int) or isinstance(count, bool) or count < 1:
        raise PolicyError("policy.approvals_required must be an integer >= 1")
    for key in ("required_approvers", "required_roles"):
        value = doc.setdefault(key, [])
        if not isinstance(value, list) or not all(isinstance(v, str) and v.strip() for v in value):
            raise PolicyError("policy.%s must be a list of non-empty strings" % key)
        if len({v.lower() for v in value}) != len(value):
            raise PolicyError("policy.%s names an entry twice" % key)
    roles = doc.setdefault("roles", {})
    if not isinstance(roles, dict) or not all(
            isinstance(k, str) and isinstance(v, list) and all(isinstance(r, str) for r in v) for k, v in roles.items()):
        raise PolicyError("policy.roles must map each approver to a list of roles")
    held = {r for v in roles.values() for r in v}
    for role in doc["required_roles"]:
        if role not in held:
            raise PolicyError("policy.required_roles names %r, which no approver in policy.roles holds" % role)
    if doc.get("approver_required"):
        raise PolicyError("policy.approver_required is a version-1 field: use required_approvers in version 2")
    floor = max(len(doc["required_approvers"]), len(doc["required_roles"]))
    if count < floor:
        doc["approvals_required"] = floor


def stem_of(rel):
    name = pathlib.PurePosixPath(rel).name
    return name[:-3] if name.endswith(".md") else name


def matches(rel, pattern):
    return fnmatch.fnmatchcase(rel, pattern)


def subjects_in_scope(repo, pattern):
    found = []
    for path in sorted(repo.rglob("*")):
        if path.is_file():
            rel = path.relative_to(repo).as_posix()
            if matches(rel, pattern):
                found.append(rel)
    return found


def approval_for(repo, policy, subject_stem):
    for rel in subjects_in_scope(repo, policy["approval_glob"]):
        if stem_of(rel) == subject_stem:
            return rel
    return None


def check_one_v1(repo, policy, rel):
    note = repo / rel
    if not note.is_file():
        return "no subject file %s" % rel
    meta = parse_front_matter(note)
    author = meta.get("author", "")
    if not author:
        return "%s names no author" % rel
    if author in policy.get("exempt_authors", []):
        return None
    stem = stem_of(rel)
    approval_rel = approval_for(repo, policy, stem)
    if approval_rel is None:
        return "missing approval for %s: no %s names subject '%s'" % (rel, policy["approval_glob"], stem)
    ameta = parse_front_matter(repo / approval_rel)
    subject_in_approval = ameta.get(policy["subject_key"], "")
    approver = ameta.get(policy["approver_key"], "")
    decision = ameta.get(policy["decision_key"], "")
    if subject_in_approval != stem:
        return "approval %s is for subject '%s', not '%s'" % (approval_rel, subject_in_approval, stem)
    if not approver:
        return "approval %s names no %s" % (approval_rel, policy["approver_key"])
    if approver.lower() == author.lower():
        return "approval of %s is not by a second seat (author and approver are both '%s')" % (rel, author)
    required = policy.get("approver_required", "")
    if required and approver.lower() != required.lower():
        return "approval of %s is by '%s', not by the required approver '%s'" % (rel, approver, required)
    if decision != policy["approved_value"]:
        return "approval of %s is not %s (%s)" % (rel, policy["approved_value"], decision)
    return None

def records_for(repo, policy, stem):
    """Every approval record under approval_glob whose subject field names the subject (version 2)."""
    found = []
    for rel in subjects_in_scope(repo, policy["approval_glob"]):
        meta = parse_front_matter(repo / rel)
        if meta.get(policy["subject_key"], "") == stem:
            found.append((rel, meta))
    return found


def roles_fillable(required_roles, approvers, roles):
    """Whether each required role can be held by a different approver among `approvers`."""
    if not required_roles:
        return True
    if len(approvers) < len(required_roles):
        return False
    held = {a: {r for r in roles.get(a, [])} for a in approvers}
    for seats in itertools.permutations(approvers, len(required_roles)):
        if all(role in held[seat] for role, seat in zip(required_roles, seats)):
            return True
    return False


def check_one_v2(repo, policy, rel):
    note = repo / rel
    if not note.is_file():
        return "no subject file %s" % rel
    meta = parse_front_matter(note)
    author = meta.get("author", "")
    if not author:
        return "%s names no author" % rel
    if author in policy.get("exempt_authors", []):
        return None
    stem = stem_of(rel)
    records = records_for(repo, policy, stem)
    if not records:
        return "missing approval for %s: no %s names subject '%s'" % (rel, policy["approval_glob"], stem)
    roles = {k.lower(): [r for r in v] for k, v in policy["roles"].items()}
    valid = []
    notes = []
    for record_rel, ameta in records:
        approver = ameta.get(policy["approver_key"], "").strip()
        decision = ameta.get(policy["decision_key"], "")
        if not approver:
            notes.append("%s names no %s" % (record_rel, policy["approver_key"]))
        elif approver.lower() == author.lower():
            notes.append("%s is the author's own (%s)" % (record_rel, approver))
        elif decision != policy["approved_value"]:
            notes.append("%s is not %s (%s)" % (record_rel, policy["approved_value"], decision))
        elif approver.lower() not in valid:
            valid.append(approver.lower())
    problems = []
    if len(valid) < policy["approvals_required"]:
        problems.append("%d of %d approvals" % (len(valid), policy["approvals_required"]))
    missing = [name for name in policy["required_approvers"] if name.lower() not in valid]
    if missing:
        problems.append("no approval by required approver(s) %s" % ", ".join(missing))
    if not roles_fillable(policy["required_roles"], valid, roles):
        problems.append("roles %s are not each held by a different approver among (%s)" % (
            ", ".join(policy["required_roles"]), ", ".join(valid) or "none"))
    if problems:
        return "approval of %s: %s%s" % (rel, "; ".join(problems), (" [%s]" % "; ".join(notes)) if notes else "")
    return None


def check_one(repo, policy, rel):
    if policy["schema"] == SCHEMA_V2:
        return check_one_v2(repo, policy, rel)
    return check_one_v1(repo, policy, rel)


def main(argv=None):
    parser = argparse.ArgumentParser(description="approval-gap check by local policy (shared candidate cand_rsi012_approval_gap, version 2)")
    parser.add_argument("--policy", required=True, help="local policy JSON (schema %s or %s)" % SCHEMAS)
    parser.add_argument("--repo", default=".", help="repository directory (default: .)")
    parser.add_argument("subjects", nargs="*", help="repo-relative subject paths (default: every subject in scope)")
    args = parser.parse_args(argv)
    try:
        policy = load_policy(args.policy)
    except PolicyError as exc:
        print("approval-gap: %s" % exc, file=sys.stderr)
        return 2
    repo = pathlib.Path(args.repo)
    if not repo.is_dir():
        print("approval-gap: no repository at %s" % args.repo, file=sys.stderr)
        return 2
    if not policy["requires_approval"]:
        print("no approval required by policy")
        return 0
    subjects = list(args.subjects)
    if not subjects:
        subjects = subjects_in_scope(repo, policy["subject_glob"])
        if not subjects:
            print("no subjects in scope (%s)" % policy["subject_glob"])
            return 0
    problems = []
    for rel in subjects:
        if not matches(rel, policy["subject_glob"]):
            continue
        problem = check_one(repo, policy, rel)
        if problem:
            problems.append(problem)
        else:
            print("approved %s" % rel)
    for problem in problems:
        print("approval gap: %s" % problem)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
