#!/usr/bin/env python3
"""Every number in `README.md`, re-derived from `snapshot.json` and this repository's git history.

Offline: it reads the snapshot and runs `git` in the checkout it lives in. No network, no model
call. `fetch.py` is what needs the network; run it only to take a fresh snapshot.

    python3 experiments/parallel-delivery/measure.py            # every table
    python3 experiments/parallel-delivery/measure.py latency    # one table, by name
"""

import datetime as dt
import json
import pathlib
import statistics as st
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SNAP = json.loads((HERE / "snapshot.json").read_text())
PULLS = SNAP["pulls"]
NUMBERS = sorted((int(n) for n in PULLS), key=int)


def when(stamp):
    return dt.datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%SZ")


def git(*args):
    done = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True)
    return done.stdout.strip()


def names(a, b, *paths):
    out = git("diff", "--name-only", a, b, "--", *paths)
    return set(out.split()) if out else set()


def classify(pull):
    """A branch's commits, split into the task, the merges of main it needed, and the records of
    re-verifying after one."""
    task, merge, again = [], [], []
    for commit in pull["commits"]:
        subject = commit["subject"]
        if len(commit["parents"]) > 1:
            merge.append(commit)
        elif subject.lower().startswith("record the") and "re-verification" in subject:
            again.append(commit)
        else:
            task.append(commit)
    return task, merge, again


def latency():
    """How long each accepted delivery waited, and how much of its branch was not the task."""
    print("## Acceptance latency, and what the branch spent it on\n")
    print(
        "pr   work finished (first commit)  merged               wait  commits: task/merge/re-run  "
        "files both sides changed"
    )
    rows = []
    for number in NUMBERS:
        pull = PULLS[str(number)]
        first = min(
            min(when(c["committed"]), when(c["authored"])) for c in pull["commits"]
        )
        merged = when(pull["merged_at"])
        task, merge, again = classify(pull)
        wait = (merged - first).total_seconds() / 60
        both = set()
        for commit in merge:
            branch_side, main_side = commit["parents"][0], commit["parents"][1]
            both |= names(branch_side, commit["sha"]) & names(main_side, commit["sha"])
        rows.append((number, first, merged, wait, len(task), len(merge), len(again), sorted(both)))
        print(
            "%-4d %s          %s  %5.0f  %d/%d/%d%s%s"
            % (
                number,
                first,
                merged,
                wait,
                len(task),
                len(merge),
                len(again),
                " " * 21,
                ", ".join(sorted(both)) if both else "-",
            )
        )
    waits = [r[3] for r in rows]
    print(
        "\nwait per accepted delivery: median %.0f min, mean %.0f, min %.0f, max %.0f, total %.0f"
        % (st.median(waits), st.mean(waits), min(waits), max(waits), sum(waits))
    )
    print(
        "commits across the 13 branches: %d the task, %d merges of main, %d records of a re-run after one"
        % (sum(r[4] for r in rows), sum(r[5] for r in rows), sum(r[6] for r in rows))
    )
    return rows


def sittings():
    """When the deliveries were actually accepted, and how much of the waiting is the gap between."""
    print("\n## The waiting is the gap between two sittings\n")
    merges = sorted((when(PULLS[str(n)]["merged_at"]), n) for n in NUMBERS)
    gaps = []
    for (earlier, _), (later, _) in zip(merges, merges[1:]):
        gaps.append(((later - earlier).total_seconds() / 60, earlier, later))
    longest = max(gaps)
    for at, number in merges:
        print("  %s  #%d" % (at, number))
    print(
        "\nlongest stretch with nothing accepted: %s -> %s = %.0f min"
        % (longest[1], longest[2], longest[0])
    )
    inside = 0.0
    for number in NUMBERS:
        pull = PULLS[str(number)]
        first = min(min(when(c["committed"]), when(c["authored"])) for c in pull["commits"])
        merged = when(pull["merged_at"])
        overlap = (min(merged, longest[2]) - max(first, longest[1])).total_seconds() / 60
        inside += max(0.0, overlap)
    total = sum(
        (
            when(PULLS[str(n)]["merged_at"])
            - min(min(when(c["committed"]), when(c["authored"])) for c in PULLS[str(n)]["commits"])
        ).total_seconds()
        / 60
        for n in NUMBERS
    )
    print(
        "waiting that falls inside that stretch: %.0f of %.0f min (%.0f%%)"
        % (inside, total, 100 * inside / total)
    )


def gap():
    """How far main had moved past the tree each branch's own gate ran on."""
    print("\n## What each merged tree contained that the branch's gate never ran on\n")
    print("pr   head       main at merge  branch base  commits  files  insertions  overlap beyond the changelogs")
    for number in NUMBERS:
        pull = PULLS[str(number)]
        head, merge_commit = pull["head_sha"], pull["merge_commit_sha"]
        main_head = git("rev-parse", merge_commit + "^1")
        base = git("merge-base", head, main_head)
        count = git("rev-list", "--count", base + ".." + main_head)
        from_main = names(base, main_head)
        from_branch = names(base, head)
        shortstat = git("diff", "--shortstat", base, main_head)
        inserted = next((w for w in shortstat.split() if w.isdigit() and shortstat.find(w) > 0), "")
        overlap = sorted(f for f in from_main & from_branch if not f.startswith("CHANGELOG"))
        changelogs = sum(1 for f in from_main & from_branch if f.startswith("CHANGELOG"))
        print(
            "%-4d %s  %s     %s   %6s %6d  %10s  %s%s"
            % (
                number,
                head[:9],
                main_head[:9],
                base[:9],
                count,
                len(from_main),
                shortstat.split()[3] if shortstat else "0",
                ("changelogs:%d  " % changelogs) if changelogs else "",
                ", ".join(overlap) if overlap else "(none)",
            )
        )


def checks():
    """Whether the gate GitHub ran had an answer when the delivery was accepted."""
    print("\n## Did a CI answer exist at the moment of the merge\n")
    runs = SNAP["runs"]
    print("pr   run on the merged head                    merged               answer before the merge?")
    for number in NUMBERS:
        pull = PULLS[str(number)]
        merged = when(pull["merged_at"])
        mine = [r for r in runs if r["head_sha"] == pull["head_sha"] and r["name"] == "CI"]
        if not mine:
            print("%-4d (no CI run on this head)%*s%s  no run" % (number, 19, "", pull["merged_at"]))
            continue
        run = mine[-1]
        state = run["conclusion"] or run["status"]
        done = when(run["updated_at"]) if run["conclusion"] else None
        verdict = "yes" if done and done < merged else "no (%s)" % state
        print(
            "%-4d %-9s %-10s attempt %d  finished %s  %s  %s"
            % (number, state, run["head_sha"][:9], run["attempt"], run["updated_at"], pull["merged_at"], verdict)
        )
    print("\nCI on the merge commits these deliveries put on main:")
    for number in NUMBERS:
        sha = PULLS[str(number)]["merge_commit_sha"]
        mine = [r for r in runs if r["head_sha"] == sha and r["name"] == "CI"]
        state = (mine[-1]["conclusion"] or mine[-1]["status"]) if mine else "no run"
        print("  #%-4d %s  %s" % (number, sha[:9], state))


def ci():
    """What CI did across the window, and what the branch-wide cancel rule cost."""
    print("\n## CI across the window %s .. %s\n" % tuple(SNAP["window"]))
    runs = [r for r in SNAP["runs"] if r["name"] == "CI"]
    tally = {}
    for run in runs:
        key = run["conclusion"] or run["status"]
        tally[key] = tally.get(key, 0) + 1
    print("CI runs: %d  %s" % (len(runs), tally))
    on_main = [r for r in runs if r["branch"] == "main"]
    day = [r for r in on_main if r["created_at"] >= "2026-12-25"]
    cancelled = [r for r in day if r["conclusion"] == "cancelled"]
    wasted = sum(
        (when(r["updated_at"]) - when(r["started_at"])).total_seconds() / 60 for r in cancelled
    )
    print(
        "on main, 2026-12-25 UTC: %d run(s) started, %d cancelled, %.0f min of wall time thrown away"
        % (len(day), len(cancelled), wasted)
    )
    settled = [r for r in on_main if r["conclusion"] in ("success", "failure")]
    if settled:
        last = settled[-1]
        after = [r for r in on_main if r["created_at"] > last["created_at"]]
        print(
            "last run on main that reached a conclusion: %s %s %s; %d run(s) on main since, none settled"
            % (last["created_at"], last["head_sha"][:9], last["conclusion"], len(after))
        )
    print("\nfailed CI runs in the window:")
    for run in runs:
        if run["conclusion"] == "failure":
            print("  %s  %-46s %s  run %d" % (run["created_at"], run["branch"], run["head_sha"][:9], run["id"]))


def changelogs():
    """The changelog defect, found by reading, as the gate added in #328 now finds it."""

    def entries(text):
        sections = []
        for line in text.splitlines():
            if line.startswith("## "):
                sections.append((line[3:].strip(), []))
            elif line.startswith("- ") and sections:
                entry = line[2:]
                if entry.startswith("**") and "**" in entry[2:]:
                    entry = entry[2:].split("**")[0]
                sections[-1][1].append(entry.strip())
        return sections

    def problems(text):
        sections = entries(text)
        unreleased = next((e for n, e in sections if n == "[Unreleased]"), None)
        if unreleased is None:
            return []
        unreleased = set(unreleased)
        found = []
        for name, listed in sections:
            if name == "[Unreleased]":
                continue
            found += [f'"{e}" is under [Unreleased] although {name} released it' for e in listed if e in unreleased]
        return found

    print("\n## A released entry copied back under [Unreleased]\n")
    for number in NUMBERS:
        for commit in PULLS[str(number)]["commits"]:
            count = 0
            for path in ("CHANGELOG.md", "CHANGELOG.zh-CN.md"):
                text = git("show", commit["sha"] + ":" + path)
                count += len(problems(text)) if text else 0
            if count:
                print(
                    "  #%-4d %s %s  %2d entries listed twice  %s"
                    % (number, commit["sha"][:9], commit["committed"], count, commit["subject"][:54])
                )


def people():
    """What needed a person, or the session coordinating the others, in the GitHub record."""
    print("\n## What needed a person\n")
    tally = {}
    for number in NUMBERS:
        pull = PULLS[str(number)]
        for event in pull["events"]:
            tally[event["event"]] = tally.get(event["event"], 0) + 1
            print("  #%-4d %-22s %s  %s" % (number, event["event"], event["at"], event["actor"]))
        for comment in pull["comments"]:
            tally["comment"] = tally.get("comment", 0) + 1
            print("  #%-4d %-22s %s  %s" % (number, "comment", comment["at"], comment["actor"]))
        tally["merge"] = tally.get("merge", 0) + 1
    print("\n  %s" % tally)
    print("  total %d action(s) for %d accepted deliveries = %.2f per delivery"
          % (sum(tally.values()), len(NUMBERS), sum(tally.values()) / len(NUMBERS)))
    print("\n  ready_for_review -> merge, per delivery:")
    for number in NUMBERS:
        pull = PULLS[str(number)]
        ready = [e for e in pull["events"] if e["event"] == "ready_for_review"]
        if ready:
            delta = (when(pull["merged_at"]) - when(ready[-1]["at"])).total_seconds()
            print("    #%-4d %6.0f s" % (number, delta))


TABLES = {
    "latency": latency,
    "sittings": sittings,
    "gap": gap,
    "checks": checks,
    "ci": ci,
    "changelogs": changelogs,
    "people": people,
}


def main():
    wanted = sys.argv[1:] or list(TABLES)
    print("snapshot taken %s; git history read from %s\n" % (SNAP["fetched_at"], ROOT))
    for name in wanted:
        TABLES[name]()


if __name__ == "__main__":
    main()
