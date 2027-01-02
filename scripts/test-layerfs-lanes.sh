#!/bin/sh
# HARNESS=target/debug/harness PATH=/path/to/layerfs/bin:$PATH sh scripts/test-layerfs-lanes.sh
# Requires LayerFS 2.0.1 or 2.0.2 with host mounts, Git and Python 3. No agent account or Orca app.
set -eu
: "${HARNESS:?set HARNESS to the harness executable}"
exec python3 -B - "$HARNESS" <<'PY'
import json
import os
from pathlib import Path
import signal
import re
import shutil
import subprocess
import sys
import tempfile
import time

harness = Path(sys.argv[1]).resolve(strict=True)
layerfs = shutil.which("layerfs")
if not layerfs:
    sys.exit("need layerfs 2.0.1 or 2.0.2 on PATH")
home = Path(tempfile.mkdtemp(prefix="lf-lanes-")).resolve()
repo, tools, seed = home/"repo", home/"bin", home/"seed"
repo.mkdir()
tools.mkdir()
(seed/"node_modules").mkdir(parents=True)
(seed/"node_modules/probe").write_text("base\n")
(home/"pressure.json").write_text('{"level":"ok"}')
env = dict(PATH=str(tools)+os.pathsep+os.environ["PATH"], HOME=str(home),
           HARNESS=str(harness), HARNESS_HOME=str(home/"home"),
           HARNESS_RESOURCE_PRESSURE_FILE=str(home/"pressure.json"),
           TMPDIR=str(home), GIT_TERMINAL_PROMPT="0",
           GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
           LAYERFS_ROOT=str(home/"lr"), LAYERFS_CALLER="demo", HARNESS_UPDATE="off")

def run(*args, **overrides):
    try:
        return subprocess.check_output(args, cwd=repo, env={**env, **overrides},
                                       text=True, timeout=180).strip()
    except subprocess.CalledProcessError as error:
        print(error.output, file=sys.stderr)
        raise

def program(name, body):
    path = tools/name
    path.write_text("#!/bin/sh\nset -eu\n"+body)
    path.chmod(0o700)

# Use the shipped runner argument templates. Only the client executables are stand-ins.
worker = r"""
case "${0##*/}:$1" in claude:-p|codex:exec) ;; *) exit 11 ;; esac
id=$(git branch --show-current)
id=${id#lane/}
test -f .git
test "$(cat node_modules/probe)" = base
echo "$id" > node_modules/probe
echo "$id" > result
git add result
git commit -qm "$id"
printf '%s\n%s\n' "${0##*/}" "$(pwd -P)" > "$HOME/$id.client"
"$HARNESS" checkpoint --task "$id" -m "Added result on the lane branch" >/dev/null
"$HARNESS" done --task "$id" --summary "Added result on the lane branch"
"""
program("claude", worker)
program("codex", worker)
program("orca", r"""
echo "$*" >> "$HOME/orca.log"
if [ "$1 $2" = "worktree show" ]; then
    printf '{"ok":true,"result":{"worktree":{"path":"%s"}}}\n' "${6#path:}"
    exit 0
fi
test "$1 $2" = 'terminal create'
shift 2
while [ "$#" -gt 0 ]; do
    case "$1" in
        --worktree) tree=$2; shift ;;
        --command) command=$2; shift ;;
    esac
    shift
done
case "$tree" in path:"$HOME"/*/work) cd "${tree#path:}" ;; *) exit 12 ;; esac
unset LAYERFS_ROOT
nohup sh -c "$command" </dev/null >"$HOME/orca-worker.log" 2>&1 &
""")
env["ORCA_CLI_COMMAND"] = str(tools/"orca")

def mounted():
    response = json.loads(run(layerfs, "workspace", "list", "--detail", "--json"))
    assert not response.get("not_listed") and not response.get("next_cursor"), response
    return response["items"]

def unmount(row):
    if home not in Path(row["path"]).parents or row["project"] != "s/h":
        raise RuntimeError(f"unexpected workspace, inspect {home}")
    # 2.0.2 always discards this disposable workspace and rejects --discard.
    run(layerfs, "workspace", "unmount", row["workspace"], *discard)

def batch(agent, count, **opts):
    config = home/"home/engineers/default/engineer.toml"
    config.write_text(f'[engineer]\nid = "ada"\n[lanes]\nmost = 4\n[tiers.flash]\nagent = "{agent}"\nmodel = "tiny"\n')
    tasks = []
    for i in range(count):
        text = run(harness, "task", "new", f"write {agent} {i}", "--no-focus",
                   "--check", "result exists :: test -f result")
        tasks.append(re.search(r"\((T-demo[^)]+)\)", text).group(1))
    print(run(harness, "lane", "start", *tasks, **opts), flush=True)
    deadline = time.monotonic()+180
    while True:
        listing = run(harness, "lane", "list")
        if all(task+" done" in listing for task in tasks):
            return {task:agent for task in tasks}
        if time.monotonic() > deadline or any(task+" "+state in listing for task in tasks
                                             for state in ("stopped","blocked","not done","interrupted")):
            raise RuntimeError(listing)
        time.sleep(0.2)

initialized = False
try:
    run("git", "init", "-q", "-b", "main")
    run("git", "config", "user.email", "lane@example.invalid")
    run("git", "config", "user.name", "lane")
    run(harness, "setup", "--name", "ada")
    run(harness, "init", "--verify", "true", "--id", "demo")
    (repo/".gitignore").write_text("node_modules/\n")
    run("git", "add", "-A")
    run("git", "commit", "-qm", "base")
    discard = ["--discard"] if "--discard" in run(layerfs, "help", "workspace", "unmount") else []
    run(layerfs, "home", "init")
    initialized = True
    run(layerfs, "store", "create", "s")
    commit = json.loads(run(layerfs, "project", "init", "s/h", seed, "--json"))["commit"]
    base = run("git", "rev-parse", "HEAD")
    run("git", "config", "--local", "harness.layerfsBase", f"{base} s/h {commit}")
    def store_kib():
        return int(run("du", "-sk", home/"lr/home/store/s").split()[0])
    baseline_kib = store_kib()
    # The first single lane gets the pinned environment with no backend override.
    clients = batch("codex", 1, ORCA_WORKTREE_ID=f"demo::{repo}")
    assert len(mounted()) == 1
    assert "[LayerFS]" in run(harness, "lane", "list")
    assert json.loads(run(harness, "lane", "list", "--json"))[0]["backend"] == "layerfs"
    one_kib = store_kib()
    clients.update(batch("claude", 4))
    rows = mounted()
    assert len(rows) == len(clients), rows
    paths = set()
    for task, agent in clients.items():
        seen, path = (home/(task+".client")).read_text().splitlines()
        work = Path(path)
        assert seen == agent and work.name == "work" and work.parent.is_mount(), path
        assert any(row["project"]=="s/h" and Path(row["path"])==work.parent for row in rows)
        assert (work/"node_modules/probe").read_text().strip() == task
        assert (work/"result").read_text().strip() == task
        assert run("git", "show", f"lane/{task}:result") == task
        assert run("git", "diff", "--name-only", f"{base}...lane/{task}") == "result"
        paths.add(path)
        if agent == "codex":
            log = (home/"orca.log").read_text()
            assert f"terminal create --worktree path:{path} " in log and "worktree create" not in log, log
    assert len(paths) == len(clients)
    assert run("git", "rev-parse", "HEAD") == base and not (repo/"result").exists()
    assert (seed/"node_modules/probe").read_text() == "base\n"
    assert json.loads(run(layerfs, "branch", "get", "s/h", "main", "--json"))["commit"] == commit
    print(f"Store allocated KiB (du, shared blocks possible): baseline={baseline_kib}, one={one_kib}, five={store_kib()}")
    task = next(iter(clients))
    work = Path((home/(task+".client")).read_text().splitlines()[1])
    lost = next(r for r in rows if r["path"] == str(work.parent))
    unmount(lost)
    # A missing mount must not be treated as a clean local directory.
    failed = subprocess.run([harness, "lane", "drop", task], cwd=repo, env=env,
                            capture_output=True, text=True, timeout=30)
    assert failed.returncode and "mount missing or changed" in failed.stdout+failed.stderr, failed
    assert len(mounted()) == 4 and run("git", "show", f"lane/{task}:result") == task
    print("LayerFS lanes: 1 automatic Codex lane in Orca, 4 automatic Claude lanes, isolated Git commits and dependency writes")
except BaseException:
    for log in [home/"orca-worker.log", *home.glob("home/engineers/default/tasks/*/lane.log")]:
        if log.is_file():
            print(log.read_text()[-1600:], file=sys.stderr)
    raise
finally:
    if initialized:
        run(harness, "lane", "stop", "--all")
        for row in mounted():
            unmount(row)
        if mounted():
            raise RuntimeError(f"remaining workspace, inspect {home}")
    if str(home) in run("mount"):
        raise RuntimeError(f"remaining mount, inspect {home}")
    # LayerFS 2.0.1 keeps its host daemon idle after unmount. Scope it to our config.
    def daemons():
        marker = f"layerfs-daemon --config {home}/lr/"
        for line in run("ps", "-axww", "-o", "pid=,command=").splitlines():
            words = line.strip().split(None, 1)
            if len(words) == 2 and marker in words[1] and words[1].endswith("/daemon.setup"):
                yield int(words[0])
    for pid in daemons():
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    for _ in range(30):
        if not list(daemons()):
            break
        time.sleep(.1)
    else:
        raise RuntimeError(f"daemon still holds {home}")
    shutil.rmtree(home)
PY
