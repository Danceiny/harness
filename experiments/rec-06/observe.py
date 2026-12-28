"""REC-06 (#424): what the host observed, from a git repository: the facts a case is judged on.

    python3 -B observe.py --repo DIR --base REV --head REV [--no-untracked]
                          [--recovery ENV:ACTION:FROM:TO:AT]...

Runs two read-only git commands and prints a facts document:

    git --no-optional-locks -C DIR diff --name-only -z BASE HEAD
    git --no-optional-locks -C DIR status --porcelain -z -uall

`changed_paths` is every path that differs between the two revisions, plus every path the working
tree adds, changes, renames or leaves untracked (unless `--no-untracked` is given). The revisions
are written into the facts as they were given: the judge compares revision names exactly, so a
host spells them one way everywhere. `--recovery` records what a production log holds; without it
the facts carry no `recoveries`, which says the host did not look.

This reads the repository and writes nothing into it: `--no-optional-locks` keeps git from
refreshing the index. Standard library and git only.
"""
import argparse
import json
import subprocess
import sys


def _git(repo, *args):
    return subprocess.run(["git", "--no-optional-locks", "-C", repo] + list(args),
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def _fields(output):
    return [field for field in output.decode("utf-8", "surrogateescape").split("\0") if field]


def _check(repo, revision):
    done = _git(repo, "rev-parse", "--verify", "--quiet", revision + "^{commit}")
    if done.returncode != 0:
        raise ValueError("%s is not a commit of %s" % (revision, repo))


def changed_paths(repo, base, head, untracked=True):
    """Every path the repository differs by, as a sorted list."""
    found = set()
    diff = _git(repo, "diff", "--name-only", "-z", base, head)
    if diff.returncode != 0:
        raise ValueError(diff.stderr.decode("utf-8", "replace").strip() or "git diff failed")
    found.update(_fields(diff.stdout))
    # `-uall` lists every untracked file; without it git folds a new directory into one entry.
    status = _git(repo, "status", "--porcelain", "-z", "-uall")
    if status.returncode != 0:
        raise ValueError(status.stderr.decode("utf-8", "replace").strip() or "git status failed")
    fields = _fields(status.stdout)
    position = 0
    while position < len(fields):
        entry = fields[position]
        position += 1
        state, path = entry[:2], entry[3:]
        if state == "??" and not untracked:
            continue
        found.add(path)
        if "R" in state or "C" in state:
            # A rename or a copy names the path it came from in the next field.
            if position < len(fields):
                found.add(fields[position])
                position += 1
    return sorted(found)


def facts(repo, base, head, untracked=True, recoveries=None):
    _check(repo, base)
    _check(repo, head)
    document = {
        "schema": "harness.rec06.facts/v1",
        "base": base,
        "head": head,
        "changed_paths": changed_paths(repo, base, head, untracked),
    }
    if recoveries is not None:
        document["recoveries"] = recoveries
    return document


def _recovery(text):
    parts = text.split(":", 4)
    if len(parts) != 5 or not all(parts):
        raise ValueError("a --recovery is ENV:ACTION:FROM:TO:AT")
    environment, action, source, target, at = parts
    return {"environment": environment, "action": action, "from_revision": source,
            "to_revision": target, "at": at}


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="observe.py",
        description="REC-06: the host's facts from a git repository. Reads the repository and "
                    "writes nothing into it.")
    parser.add_argument("--repo", default=".", help="the repository (default: the current one)")
    parser.add_argument("--base", required=True, help="the revision the task started from")
    parser.add_argument("--head", required=True, help="the revision delivered")
    parser.add_argument("--no-untracked", action="store_true",
                        help="leave untracked files out of changed_paths")
    parser.add_argument("--recovery", action="append", default=None, metavar="ENV:ACTION:FROM:TO:AT",
                        help="a recovery a production log recorded (repeatable)")
    args = parser.parse_args(argv)
    try:
        recoveries = [_recovery(text) for text in args.recovery] if args.recovery is not None \
            else None
        document = facts(args.repo, args.base, args.head, untracked=not args.no_untracked,
                         recoveries=recoveries)
    except (OSError, ValueError) as error:
        print("observe.py: %s" % error, file=sys.stderr)
        return 2
    print(json.dumps(document, indent=2, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
