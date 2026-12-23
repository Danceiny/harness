"""Public twin-repo replay. The browser and deployment are local simulations.

The holdout scenarios are built from the same payloads, the same quote rule and the same
observation shape, through the pure helpers below. revision() gives a deterministic
synthetic SHA for a repository payload, so the synthetic scenarios need no git and no
clock; sample() additionally commits the payloads into two temporary git repositories to
show the target checks passing for real.
"""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile


def revision(repo, payload):
    """Deterministic synthetic commit SHA for a repository payload (offline model)."""
    label = ",".join("%s=%s" % (key, payload[key]) for key in sorted(payload))
    return hashlib.sha256(("idv:%s:%s" % (repo, label)).encode()).hexdigest()[:40]


PAYLOADS = {
    "web": {"guests": 2},
    "web_usd": {"guests": 2, "currency": "USD"},
    "api": {"rate": 100, "currency": "CNY"},
    "api_old": {"rate": 100},
    "api_120": {"rate": 120, "currency": "CNY"},
}


def revisions():
    """Name -> synthetic revision for each payload variant."""
    return {
        name: revision("web" if name.startswith("web") else "api", payload)
        for name, payload in PAYLOADS.items()
    }


def payload_by_revision():
    """Synthetic revision -> payload, used by the simulated read-only probe."""
    return {revision("web" if name.startswith("web") else "api", payload): payload
            for name, payload in PAYLOADS.items()}


def quote(web_payload, api_payload):
    """The browser quote: guests times the deployed API rate."""
    return web_payload["guests"] * api_payload["rate"]


def sample(fixed=False):
    """Both target checks pass. Only the API revision changes on redeploy."""
    with tempfile.TemporaryDirectory(prefix="idv-") as scratch:
        root = Path(scratch)
        env = dict(PATH=os.environ["PATH"], HOME=scratch, HARNESS_HOME=scratch,
                   GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                   GIT_AUTHOR_NAME="Fixture", GIT_COMMITTER_NAME="Fixture",
                   GIT_AUTHOR_EMAIL="fixture@example.invalid",
                   GIT_COMMITTER_EMAIL="fixture@example.invalid",
                   GIT_AUTHOR_DATE="2000-01-01T00:00:00Z",
                   GIT_COMMITTER_DATE="2000-01-01T00:00:00Z")

        def git(repo, *args):
            return subprocess.check_output(
                ["git", *args], cwd=root / repo, env=env, text=True
            ).strip()

        def commit(repo, payload):
            (root / repo / "data.json").write_text(json.dumps(payload))
            git(repo, "add", "data.json")
            git(repo, "commit", "-qm", "fixture")
            return git(repo, "rev-parse", "HEAD")

        targets = {}
        for repo in ("web", "api"):
            (root / repo).mkdir()
            git(repo, "init", "-q")
        targets["web"] = commit("web", {"guests": 2})
        old_api = commit("api", {"rate": 100})
        targets["api"] = commit("api", {"rate": 100, "currency": "CNY"})
        for repo, required in (("web", {"guests": 2}), ("api", {"rate": 100, "currency": "CNY"})):
            if json.loads(git(repo, "show", "HEAD:data.json")) != required:
                raise ValueError(f"{repo} target check failed")

        runtime = root / "runtime.json"
        runtime.write_text(json.dumps(dict(targets, api=targets["api"] if fixed else old_api)))
        deployed = json.loads(runtime.read_text())
        web, api = (json.loads(git(repo, "show", deployed[repo] + ":data.json"))
                    for repo in ("web", "api"))
        readings = [("web", deployed["web"]), ("api", deployed["api"]),
                    ("quote", quote(web, api))]
        return {
            "schema": "idv.claim/v1", "task": "quote-1", "environment": "local", "builder": "builder",
            "targets": targets,
            "observations": [
                {"id": key, "value": value, "evidence": f"E{i}", "at": 1000,
                 "source": "browser" if key == "quote" else "runtime",
                 "environment": "local", "actor": "verifier", "versions": deployed.copy()}
                for i, (key, value) in enumerate(readings, 1)
            ],
        }
