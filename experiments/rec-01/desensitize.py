"""REC-01 real-history samples: turn raw public merge records into a fixture that carries no identifier.

  python3 -B desensitize.py RAW.json > fixtures/real-two-repo.json

RAW.json holds what the public API says about merged pull requests of the repositories a sample
is taken from. It is never committed; this script is the whole, reviewable transformation, and
what it writes is what the repository keeps:

  * a repository name becomes its alias (`svc-a`, `svc-b`) and a pull request number its number
    plus a constant offset per repository — every gap between numbers stays what it was;
  * a merge commit becomes the first 40 hex digits of `sha256("rec01/" + <merge commit>)` —
    a pseudonym in the shape of a revision, which nobody can read back without the raw record;
  * every timestamp moves by one constant, so that the earliest event lands on `shift_to` —
    every interval between events stays what it was;
  * the merge events are labelled `real`; what the raw input lists under `annotations` (the
    task binding, a deployment the record does not hold) is labelled `annotated`;
  * events are put in time order and numbered from 1.

The raw input:

  {
    "name": "real-two-repo",
    "shift_to": "2026-01-05T04:00:00Z",
    "repos": {"<repo>": {"alias": "svc-a", "pr_offset": -600}},
    "merges": [{"repo": "<repo>", "pr": 734, "sha": "<merge commit>", "at": "<merged_at>"}],
    "annotations": [
      {"id": "t-x", "kind": "task", "at": "...", "task": "T-x", "owner": "...", "env": "prod",
       "requires": ["<repo>#<pr>"]},
      {"id": "d-x", "kind": "deploy", "at": "...", "env": "prod", "repo": "<repo>",
       "sha_of": "<repo>#<pr>"}
    ],
    "provenance": "where the records come from",
    "expect": {…}
  }

In `expect`, `{ref:<repo>#<pr>}` is that pull request's alias and number, `{sha:<repo>#<pr>}` the
pseudonym of its merge commit, and `{rev:<repo>#<pr>+<repo>#<pr>}` the revision digest of those
pull requests (the formula the README states, computed here without the engine).

Standard library only. Reads one file, writes the fixture to standard output, nothing else.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from datetime import datetime, timezone

PLACEHOLDER = re.compile(r"\{(ref|sha|rev):([^{}]+)\}")


def moment(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).astimezone(timezone.utc)


def stamp(value):
    return value.strftime("%Y-%m-%dT%H:%M:%SZ")


def pseudonym(sha):
    return hashlib.sha256(("rec01/" + sha).encode("utf-8")).hexdigest()[:40]


def digest(revisions):
    text = "\n".join("%s@%s" % (repo, revisions[repo]) for repo in sorted(revisions))
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:12]


def parse_ref(text):
    repo, _, number = text.rpartition("#")
    if not repo or not number.isdigit():
        raise ValueError("not a repo#number reference: %r" % (text,))
    return repo, int(number)


def desensitize(raw):
    """The fixture for a raw record: a dict with `name`, `provenance`, `events` and `expect`."""
    merges = {}
    for merge in raw["merges"]:
        repo, number = merge["repo"], merge["pr"]
        info = raw["repos"][repo]
        shifted = number + info["pr_offset"]
        if shifted <= 0:
            raise ValueError("%s#%d shifts to %d: choose another offset" % (repo, number, shifted))
        merges[(repo, number)] = {
            "alias": info["alias"],
            "pr": shifted,
            "sha": pseudonym(merge["sha"]),
        }

    def identified(text):
        found = merges.get(parse_ref(text))
        if found is None:
            raise ValueError("no merge record for %r" % (text,))
        return found

    dated = []
    for merge in raw["merges"]:
        found = merges[(merge["repo"], merge["pr"])]
        dated.append((moment(merge["at"]), {
            "id": "m-%s-%d" % (found["alias"], found["pr"]),
            "kind": "merge",
            "origin": "real",
            "repo": found["alias"],
            "pr": found["pr"],
            "sha": found["sha"],
        }))
    for note in raw["annotations"]:
        event = {"id": note["id"], "kind": note["kind"], "origin": "annotated"}
        if note["kind"] == "task":
            event.update({
                "task": note["task"],
                "owner": note["owner"],
                "env": note["env"],
                "requires": ["%s#%d" % (m["alias"], m["pr"]) for m in map(identified, note["requires"])],
            })
        elif note["kind"] == "deploy":
            found = identified(note["sha_of"])
            event.update({"env": note["env"], "repo": found["alias"], "sha": found["sha"]})
        else:
            raise ValueError("an annotation is a task or a deploy, not %r" % (note["kind"],))
        dated.append((moment(note["at"]), event))
    if not dated:
        raise ValueError("the raw record holds no event")

    shift = moment(raw["shift_to"]) - min(when for when, _ in dated)
    dated.sort(key=lambda pair: pair[0])  # stable: equal times keep the order they were listed in
    events = []
    for seq, (when, event) in enumerate(dated, 1):
        events.append(dict({"seq": seq, "at": stamp(when + shift)}, **event))

    def resolve(text):
        def swap(found):
            kind, body = found.group(1), found.group(2)
            if kind == "rev":
                parts = [identified(part) for part in body.split("+")]
                return digest({part["alias"]: part["sha"] for part in parts})
            found_merge = identified(body)
            if kind == "ref":
                return "%s#%d" % (found_merge["alias"], found_merge["pr"])
            return found_merge["sha"]

        return PLACEHOLDER.sub(swap, text)

    def walk(value):
        if isinstance(value, str):
            return resolve(value)
        if isinstance(value, list):
            return [walk(item) for item in value]
        if isinstance(value, dict):
            return {key: walk(item) for key, item in value.items()}
        return value

    origins = [event["origin"] for event in events]
    return {
        "name": raw["name"],
        "provenance": {
            "kind": "real",
            "note": raw["provenance"],
            "real_events": origins.count("real"),
            "annotated_events": origins.count("annotated"),
        },
        "events": events,
        "expect": walk(raw["expect"]),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(prog="desensitize.py", description=__doc__.splitlines()[0])
    parser.add_argument("raw", help="the raw record (never committed)")
    args = parser.parse_args(sys.argv[1:] if argv is None else list(argv))
    try:
        with open(args.raw, "r", encoding="utf-8") as handle:
            raw = json.load(handle)
        fixture = desensitize(raw)
    except (ValueError, KeyError, OSError) as error:
        print("error: %s" % error, file=sys.stderr)
        return 2
    print(json.dumps(fixture, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
