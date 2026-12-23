"""Public twin-repo replay. The browser and deployment are local simulations."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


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
                    ("quote", web["guests"] * api["rate"])]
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
