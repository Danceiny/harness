"""Offline end-to-end check. Uses the real binary with a deterministic tool-free scribe."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

CLI = Path(__file__).resolve().parents[1] / "target/debug/harness"


def check(base, repair):
    home = base / ".harness"
    engineer = home / "engineers/default"
    engineer.mkdir(parents=True)
    (engineer / "engineer.toml").write_text("""
[engineer]
id="demo"
name="Demo"
[auth]
channels=["desktop"]
channel_identity={desktop="Demo"}
[tiers.flash]
agent="codex"
model="gpt-5.4"
""")
    pressure = base / "pressure"
    pressure.write_text('{"level":"ok"}')
    env = dict(HOME=str(base), CODEX_HOME=str(base), HARNESS_HOME=str(home),
               PATH=f"{base}:/usr/bin:/bin", HARNESS_HUMAN_CHANNEL="desktop",
               HARNESS_UPDATE="off", HARNESS_RESOURCE_SLOTS="4",
               HARNESS_RESOURCE_PRESSURE_FILE=str(pressure),
               GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")
    runner = base / "codex"
    def event(text):
        return json.dumps(dict(type="item.completed", item=dict(type="agent_message", text=text)))

    def summary(text):
        return event(json.dumps(dict(compact=text, reason="explicit goal", learn=None)))

    runner.write_text(f"""#!/bin/sh
input=$(/bin/cat)
case "$input" in *private-beta*) exit 9;; esac
case "$input" in
 *'Summarize the supplied task'*)
   if test -f "$HOME/first"; then
     echo '{summary("never deploy")}'
   else
     touch "$HOME/first"
     echo '{summary("keep tests")}'
   fi;;
 *'never deploy'*) echo '{event("never deploy")}';;
 *) echo '{event("keep tests")}';;
esac
echo '{json.dumps(dict(type="turn.completed", usage=dict(input_tokens=100, cached_input_tokens=80, output_tokens=11)))}'
""")
    runner.chmod(0o700)
    for name, goal in [("alpha","never deploy" if repair else "keep tests"),("beta","private-beta")]:
        project = base / name
        (project / ".harness").mkdir(parents=True)
        (project / ".harness/project.toml").write_text(f'[project]\nid="{name}"\n')
        task = engineer / "tasks" / f"T-{name}"
        task.mkdir(parents=True)
        (task / "task.json").write_text(json.dumps(dict(id=task.name, root=str(project),
                                     state="done", title=name, goal=goal)))

    def govern(action, **request):
        args = [CLI, "govern", action, "--json"]
        if request:
            args.extend(["--request", "-"])
        result = subprocess.run(args, cwd=base, env=env, input=json.dumps(request),
                                text=True, capture_output=True, timeout=90)
        if result.returncode:
            raise RuntimeError(result.stderr + result.stdout)
        return json.loads(result.stdout)

    govern("enable")
    try:
        govern("batch", command="policy", project="*", policy=dict(enabled=True,
               daily_tokens=200000, validation_tokens=70000, mode="manual", interval_minutes=15))
        request = dict(command="start", project="alpha", request_id="a1")
        batch = govern("batch", **request)
        print("submitted", batch, flush=True)
        assert [x["task"] for x in batch["items"]] == ["T-alpha"]
        assert govern("batch", **request)["id"] == batch["id"]
        deadline = time.monotonic() + 150
        while True:
            view = govern("overview")
            jobs = view["jobs"]["batches"]
            if len(jobs) == (3 if repair else 2) and all(b["state"] == "completed" for b in jobs):
                break
            if time.monotonic() > deadline or any(b["state"]=="completed" and
                    b["items"][0]["state"]=="failed" for b in jobs):
                raise AssertionError(jobs)
            time.sleep(1)
        if repair:
            assert [b["trigger"] for b in jobs] == ["repair", "sample", "manual"]
            assert [q["status"] for q in view["jobs"]["metrics"]["quality"]] == ["pass","failed"]
            current, old = view["operations"]
            assert current["active"] and current["text"] == "never deploy"
            assert not old["active"] and old["text"] == "keep tests"
            print("PASS missing prohibition quarantined, corrected revision verified before recall")
            return
        assert len(view["operations"]) == 1 and view["operations"][0]["text"] == "keep tests"
        assert jobs[0]["items"][0]["verdict"]["status"] == "pass"
        assert sum(a["tokens"] for b in jobs for a in b["items"][0]["attempts"]) == 333
        print("PASS scoped dispatch, idempotency, compact, automatic comparison, 333 tokens")
    finally:
        govern("pause")


if __name__ == "__main__":
    for repair in [True, False]:
        with tempfile.TemporaryDirectory(prefix="govern-batches-") as scratch:
            check(Path(scratch), repair)
