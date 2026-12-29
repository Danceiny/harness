"""Check patch increments against distinct product changes in the committed changelog."""

import json
import re
import subprocess
import sys

MANIFESTS = {"cli": "rust/Cargo.toml", "desktop": "apps/desktop/tauri.conf.json"}


def git(*args):
    return subprocess.check_output(["git", *args], text=True)


def version(product, rev):
    data = git("show", f"{rev}:{MANIFESTS[product]}")
    if product == "desktop":
        return json.loads(data)["version"]
    return re.search(r'^version\s*=\s*"([^"]+)"', data, re.M)[1]


def changes(product, rev):
    # One key per bullet. Moving a bullet to a dated section or rewording it
    # doesn't create another feature. Only the English copy holds the keys.
    pattern = rf"^- .+?<!-- {product} (?:feature|fix) ([a-z0-9-]+) -->"
    return set(re.findall(pattern, git("show", f"{rev}:CHANGELOG.md"), re.M))


def releases(product, rev):
    # A config edit or a same-version rebuild must never reset the counter.
    history = git("log", "--first-parent", "--format=%H", rev, "--", MANIFESTS[product])
    latest = None
    for commit in history.splitlines():
        value = version(product, commit)
        if latest and latest[0] != value:
            yield latest
        latest = value, commit
    if latest:
        yield latest


def check(product, rev):
    history = releases(product, rev)
    current, bump = next(history)
    if not git("ls-tree", "--name-only", bump, "--", "scripts/check-patch.py"):
        return  # The version predates this policy.
    previous, baseline = next(history, (None, None))
    if not previous:
        return
    old, new = previous.split("."), current.split(".")
    if old[:2] == new[:2] and int(new[2]) > int(old[2]):
        required = 10 * (int(new[2]) - int(old[2]))
        count = len(changes(product, bump) - changes(product, baseline))
        if count < required:
            sys.exit(f"{product} {previous} -> {current}: {count}/{required} distinct "
                     "features or fixes. Keep the current version and identify "
                     "changes in CHANGELOG.md as described in CONTRIBUTING.md.")


if __name__ == "__main__":
    if git("rev-parse", "--is-shallow-repository").strip() != "false":
        sys.exit("Patch checks need full git history (fetch-depth: 0).")
    for name in sys.argv[2:] or MANIFESTS:
        check(name, sys.argv[1])
