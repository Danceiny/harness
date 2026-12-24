import json
import os
import subprocess as sp
from pathlib import Path as P

ROOT = P(os.environ["RQ_WORKDIR"]).resolve()


def invoke(binary, cwd, cmd, data=None):
    h = cwd.parent / "home"
    hh = h / ".harness"
    h.mkdir(exist_ok=True)
    env = dict(
        HOME=str(h),
        HARNESS_HOME=str(hh),
        PATH="/usr/bin:/bin",
        HARNESS_NOW="2026-12-20T10:00:00Z",
        LC_ALL="C",
    )
    out = sp.run(
        [str(ROOT / binary), *cmd],
        input=json.dumps(data, ensure_ascii=False) if data else None,
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
    )
    if out.returncode:
        raise RuntimeError(out.stderr[:200] + out.stdout[:150])
    return out.stdout


def setup(root, b):
    p = root / "repo"
    p.mkdir(parents=True)
    (p / ".harness").mkdir()
    (p / ".harness/project.toml").write_text('[project]\nid = "demo"\n')
    sp.run(["git", "init", "-q", "-b", "main"], cwd=p, check=True)
    invoke(b, p, ["setup", "--name", "Ada", "--role", "engineer", "--id", "ada-test"])
    invoke(b, p, ["task", "new", "Check requirements", "--due", "4h", "--dod", "Verify behavior"])
    return p


def hook(b, p, text, agent="codex"):
    raw = invoke(
        b,
        p,
        ["hook", "prompt", "--agent", agent],
        dict(cwd=str(p), prompt=text, session_id="trial"),
    )
    if raw.startswith("{"):
        return json.loads(raw)["hookSpecificOutput"]["additionalContext"]
    return raw
