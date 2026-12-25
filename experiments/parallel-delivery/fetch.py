#!/usr/bin/env python3
"""Fetch the GitHub facts this measurement rests on into `snapshot.json`.

Needs network and `gh`. `measure.py` reads the snapshot and the local git history and needs
neither. Only the fields the report cites are kept, so a reviewer can read the whole snapshot.

    python3 experiments/parallel-delivery/fetch.py        # rewrites snapshot.json
"""

import datetime as dt
import json
import pathlib
import subprocess

REPO = "Danceiny/harness"
# The two rounds of parallel cloud sessions this report measures, as the roadmap (#14) names them.
ROUND2 = [304, 305, 306, 307, 309, 310, 311]
ROUND3 = [321, 323, 325, 326, 328, 330]
# The window the two rounds ran in, used for the CI tallies.
WINDOW = ("2026-12-24T14:00:00Z", "2026-12-25T08:00:00Z")


def api(path):
    out = subprocess.run(
        ["gh", "api", f"repos/{REPO}/{path}"], capture_output=True, text=True, check=True
    )
    return json.loads(out.stdout)


def pages(path, pages_wanted=7):
    items = []
    for page in range(1, pages_wanted + 1):
        sep = "&" if "?" in path else "?"
        got = api(f"{path}{sep}per_page=100&page={page}")
        got = got["workflow_runs"] if isinstance(got, dict) else got
        items += got
        if len(got) < 100:
            break
    return items


def main():
    snapshot = {
        "fetched_at": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "repo": REPO,
        "window": WINDOW,
        "round2": ROUND2,
        "round3": ROUND3,
        "pulls": {},
        "runs": [],
    }
    for number in ROUND2 + ROUND3:
        pull = api(f"pulls/{number}")
        commits = api(f"pulls/{number}/commits?per_page=100")
        files = api(f"pulls/{number}/files?per_page=100")
        timeline = api(f"issues/{number}/timeline?per_page=100")
        comments = api(f"issues/{number}/comments?per_page=100")
        snapshot["pulls"][str(number)] = {
            "title": pull["title"],
            "created_at": pull["created_at"],
            "merged_at": pull["merged_at"],
            "merged_by": (pull["merged_by"] or {}).get("login"),
            "base": pull["base"]["ref"],
            "head_ref": pull["head"]["ref"],
            "head_sha": pull["head"]["sha"],
            "merge_commit_sha": pull["merge_commit_sha"],
            "changed_files": pull["changed_files"],
            "additions": pull["additions"],
            "deletions": pull["deletions"],
            "touches_changelog": any(f["filename"].startswith("CHANGELOG") for f in files),
            "commits": [
                {
                    "sha": c["sha"],
                    "parents": [p["sha"] for p in c["parents"]],
                    "committed": c["commit"]["committer"]["date"],
                    "authored": c["commit"]["author"]["date"],
                    "subject": c["commit"]["message"].split("\n")[0],
                }
                for c in commits
            ],
            "events": [
                {"event": e["event"], "at": e["created_at"], "actor": (e.get("actor") or {}).get("login")}
                for e in timeline
                if e["event"]
                in ("base_ref_changed", "ready_for_review", "convert_to_draft", "head_ref_force_pushed")
            ],
            "comments": [
                {"at": c["created_at"], "actor": c["user"]["login"], "body": c["body"]} for c in comments
            ],
        }
    for run in pages("actions/runs"):
        if not (WINDOW[0] <= run["created_at"] <= WINDOW[1]):
            continue
        snapshot["runs"].append(
            {
                "id": run["id"],
                "name": run["name"],
                "branch": run["head_branch"],
                "head_sha": run["head_sha"],
                "attempt": run["run_attempt"],
                "status": run["status"],
                "conclusion": run["conclusion"],
                "created_at": run["created_at"],
                "started_at": run["run_started_at"],
                "updated_at": run["updated_at"],
                "event": run["event"],
            }
        )
    snapshot["runs"].sort(key=lambda r: r["created_at"])
    out = pathlib.Path(__file__).with_name("snapshot.json")
    out.write_text(json.dumps(snapshot, indent=1, ensure_ascii=False) + "\n")
    print(f"{out}: {len(snapshot['pulls'])} pull request(s), {len(snapshot['runs'])} workflow run(s)")


if __name__ == "__main__":
    main()
