#!/usr/bin/env python3
"""V02 (#124): independent read-only probe used to build realistic claims.

In this offline pilot the probe is simulated: it reads the deployed revisions from the
runtime map (`runtime.json`) when a git-backed scratch directory is given, and otherwise
resolves the synthetic revisions through the fixture's payload table. It derives the
browser quote from the two deployed payloads and never writes into the repos or the map.

Run:
  python3 -B verifier/probe.py --root <scratch dir>   # git-backed scratch from fixture.sample()
  python3 -B verifier/probe.py --runtime '<json>'     # synthetic runtime map
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import subprocess
import sys

GUESTS = 2


def _git(root, repo, *args):
    return subprocess.check_output(
        ["git", *args], cwd=str(Path(root) / repo), text=True,
        env={"PATH": "/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null"},
    ).strip()


def read_runtime(root):
    """The deployment map: the revisions the runtime says are deployed."""
    return json.loads((Path(root) / "runtime.json").read_text())


def read_payload(root, repo, revision):
    """Read data.json of one deployed revision from the repo's history (read-only)."""
    return json.loads(_git(root, repo, "show", "%s:data.json" % revision))


def probe_git(root, at, environment="local", actor="verifier", evidence_prefix="P"):
    """Git-backed probe: read revisions from runtime.json, payloads from the two repos."""
    deployed = read_runtime(root)
    web = read_payload(root, "web", deployed["web"])
    api = read_payload(root, "api", deployed["api"])
    return _observations(deployed, web, api, at, environment, actor, evidence_prefix)


def probe_synthetic(runtime, at, environment="local", actor="verifier", evidence_prefix="P"):
    """Synthetic probe: resolve revisions through the fixture payload table."""
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
    from fixture import payload_by_revision  # noqa: E402

    table = payload_by_revision()
    deployed = dict(runtime)
    web = table.get(deployed.get("web"), {"guests": GUESTS})
    api = table.get(deployed.get("api"), {"rate": 0})
    return _observations(deployed, web, api, at, environment, actor, evidence_prefix)


def _observations(deployed, web, api, at, environment, actor, evidence_prefix):
    readings = [("web", deployed["web"]), ("api", deployed["api"]),
                ("quote", web.get("guests", GUESTS) * api.get("rate", 0))]
    rows = []
    for index, (key, value) in enumerate(readings, 1):
        rows.append({
            "id": key, "value": value, "evidence": "%s%d" % (evidence_prefix, index),
            "at": at, "source": "browser" if key == "quote" else "runtime",
            "environment": environment, "actor": actor, "versions": dict(deployed),
        })
    return rows


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root")
    parser.add_argument("--runtime")
    parser.add_argument("--at", type=int, default=1000)
    parser.add_argument("--environment", default="local")
    parser.add_argument("--actor", default="verifier")
    args = parser.parse_args(argv)
    if args.root:
        rows = probe_git(args.root, args.at, args.environment, args.actor)
    elif args.runtime:
        rows = probe_synthetic(json.loads(args.runtime), args.at, args.environment, args.actor)
    else:
        parser.error("give --root or --runtime")
    print(json.dumps({"schema": "idv.probe/v1", "simulated": True, "observations": rows},
                     indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
