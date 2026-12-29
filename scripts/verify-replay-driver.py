#!/usr/bin/env python3
"""One-shot driver for trusted, pre-provisioned, disposable fixtures.

  export VERIFY_REPLAY_ROOT=/absolute/path/to/disposable-fixtures
  python3 scripts/verify-replay.py pair cases.json scripts/verify-replay-driver.py warm results.jsonl

Prepare ROOT/<project>/<head>/<scenario>/{original,candidate}/ independently.
Each arm contains a clean Git folder repo/, a disposable home/ (including
.harness/ if seeded), and fixture.json. Example for a direct verification:

  {"entry":"direct","command":["make","verify"],"toolchain":["rustc","-Vv"],
   "cache_snapshot":"build-cache-2026-12-29",
   "checks":{"fmt":"ok +fmt .*","docs":"ok +docs .*"}}

For the two native application gates use "checks":"native". The driver
reads the current tier plan or the exported Node check list in the isolated
fixture before timing. A check marked always must execute. Unknown and
manual backend plans are excluded from automated acceptance, never counted
as passes. For other gates supply ALL check names and full-line success patterns for the sample, including
any reused checks. The example only covers two checks. An arm wrapping harness
can also match fresh output.log lines under home/.harness. Set optional
"remote_hit" and "fallback" to full-line patterns for the driver's respective
diagnostics. A generic shared hit alone cannot establish a remote hit.

Provisioners own cache equivalence: restore the same immutable native cache
snapshot (including ignored build outputs) for both arms and name it above.
Set origin/main to the sample base for hotel-fe. BASE is exported for hotel-be.
Use a trusted wrapper command if additional tooling, paths or telemetry are
needed. The command receives a small environment and runs as the caller, not
in a security sandbox. Each arm is consumed once. Keep evidence/ private and
retire the whole fixture under project policy after collecting results.
"""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import time


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def fixture(request):
    sample = request["sample"]
    root = Path(os.environ["VERIFY_REPLAY_ROOT"])
    require(root.is_absolute(), "use an absolute fixture root")
    root = root.resolve(strict=True)
    directory = root
    for part in (sample["project"], sample["head"], request["scenario"], request["arm"]):
        require(re.fullmatch(r"[A-Za-z0-9_-]+", part), "invalid path component")
        directory /= part
    require(directory.resolve(strict=True) == directory, "fixture alias")
    for name in ("repo", "home", "fixture.json"):
        path = directory / name
        require(path.resolve(strict=True) == path, f"fixture alias in {name}")
    home = directory / "home"
    require(home.is_dir() and not (home / ".harness").is_symlink(), "invalid scratch home")
    cfg = json.loads((directory / "fixture.json").read_text())
    for key in ("command", "toolchain"):
        argv = cfg[key]
        require(isinstance(argv, list) and argv and all(isinstance(v, str) for v in argv), key)
    require(cfg["entry"] in ("direct", "harness"), "invalid entry")
    require(isinstance(cfg["cache_snapshot"], str) and cfg["cache_snapshot"].strip(), "cache snapshot")
    checks = cfg["checks"]
    require(checks == "native" or isinstance(checks, dict) and checks, "empty check inventory")
    for key, pattern in (checks.items() if checks != "native" else []):
        require(key and pattern and not re.fullmatch(pattern, ""), "empty check marker")
    env = dict(PATH=os.environ["PATH"], HOME=str(home), HARNESS_HOME=str(home / ".harness"),
               HARNESS_UPDATE_CHECK="never", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
               GIT_OPTIONAL_LOCKS="0", BASE=sample["base"], LC_ALL="C")
    return root, directory, cfg, env


def clean(root, directory, env, sample):
    repo = directory / "repo"

    def git(*argv):
        return subprocess.check_output(["git", *argv], cwd=repo, env=env, text=True).strip()

    require(Path(git("rev-parse", "--show-toplevel")).resolve() == repo, "wrong repo")
    common = (repo / git("rev-parse", "--git-common-dir")).resolve()
    require(root in common.parents, "Git metadata outside fixtures")
    require(git("rev-parse", "HEAD") == sample["head"], "wrong revision")
    require(git("rev-list", "--parents", "-1", "HEAD").split() == [sample["head"], sample["base"]],
            "wrong parent")
    if sample["project"] == "hotel-fe":
        require(git("merge-base", "origin/main", "HEAD") == sample["base"], "wrong origin/main")
    require(not git("status", "--porcelain", "--untracked-files=all", "--ignore-submodules=none"),
            "dirty source")


def native_checks(sample, plan):
    """Require the native success trailer as well as every planned step."""
    backend = sample["project"] == "hotel-be"
    if backend:
        require(plan["base"] == sample["base"], "wrong backend baseline")
        require(not plan["manual"] and not plan["uncovered"], "manual or uncovered backend plan")
        checks = plan["checks"]
        trailer = "Verified-Tier: " + re.escape(plan["tier"])
    else:
        require(sample["project"] == "hotel-fe", "no native verifier for project")
        checks = plan
        trailer = "Verified-Tier: FE-full PASS@" + re.escape(sample["head"])
    patterns = {}
    for check in checks:
        name = check["name" if backend else "id"]
        require(name and name not in patterns and name != "@gate", "ambiguous check name")
        if backend:
            status = "PASS" if check.get("always") else "(?:PASS|CACHED)"
            patterns[name] = status + r" +" + re.escape(name) + r" .+ [0-9]+\.[0-9]+s log=.+"
        else:
            patterns[name] = "PASS " + re.escape(name) + " exit=0 log=.+"
    require(patterns, "empty native plan")
    patterns["@gate"] = trailer
    return patterns


def discover(directory, sample, env):
    if sample["project"] == "hotel-be":
        argv = [sys.executable, "-B", "build/scripts/verify/plan.py", "--json"]
    else:
        require(sample["project"] == "hotel-fe", "unsupported native project")
        argv = ["node", "--input-type=module", "-e",
                'import {verificationChecks} from "./scripts/verification.mjs";'
                'console.log(JSON.stringify(verificationChecks(process.cwd())))']
    raw = subprocess.check_output(argv, cwd=directory / "repo", env=env, stdin=subprocess.DEVNULL)
    return native_checks(sample, json.loads(raw))


def logs(home):
    return {p for p in home.rglob("output.log") if p.is_file() and p.resolve() == p}


def verify(directory, cfg, env):
    evidence = directory / "evidence"
    evidence.mkdir(mode=0o700)
    output = evidence / "gate.log"
    home = Path(env["HARNESS_HOME"])
    before = logs(home)
    start = time.monotonic_ns()
    with output.open("xb") as log:
        command = subprocess.run(cfg["command"], cwd=directory / "repo", env=env,
                                 stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
    elapsed = time.monotonic_ns() - start
    patterns = {k: re.compile(v) for k, v in cfg["checks"].items()}
    markers = {k: re.compile(cfg[k]) for k in ("fallback", "remote_hit") if cfg.get(k)}
    matched = {}
    digests = {}
    diagnostics = {}
    sources = [output] + sorted(logs(home) - before)
    for path in sources:
        name = str(path.relative_to(directory))
        digest = hashlib.sha256()
        with path.open("rb") as stream:
            for number, raw in enumerate(stream, 1):
                digest.update(raw)
                line = raw.decode(errors="replace").rstrip("\r\n")
                for key, pattern in patterns.items():
                    if key not in matched and pattern.fullmatch(line):
                        matched[key] = {"log": name, "line": number}
                        break
                for key, pattern in markers.items():
                    if pattern.fullmatch(line):
                        diagnostics[key] = line
        digests[name] = digest.hexdigest()
    checks = {k: "pass" if k in matched else "fail" for k in patterns}
    return dict(evidence=str(evidence), checks=checks, stages_ms={"gate": elapsed / 1e6},
                fallback=diagnostics.get("fallback"), remote_hit="remote_hit" in diagnostics,
                command_exit=command.returncode,
                matches=matched, log_sha256=digests)


def main(action, request):
    if action == "cleanup":
        return 0  # The provisioner owns the fixtures and retained evidence.
    root, directory, cfg, env = fixture(request)
    sample = request["sample"]
    if sample["project"] == "hotel-be":
        env["HB_VERIFY_DIR"] = str(directory / "home" / "backend-cache")
    ticket = Path.cwd() / "prepared.json"
    identity = dict(request=request, directory=str(directory), config=cfg)
    if action == "prepare":
        require(not (directory / "evidence").exists(), "already consumed")
        clean(root, directory, env, sample)
        version = subprocess.check_output(cfg["toolchain"], cwd=directory / "repo", env=env)
        require(version.strip(), "empty toolchain version")
        if cfg["checks"] == "native":
            identity["native"] = discover(directory, sample, env)
        with ticket.open("x") as stream:
            json.dump(identity, stream)
        print(json.dumps(dict(head=sample["head"], base=sample["base"], host=platform.node(),
                              entry=cfg["entry"], cache_snapshot=cfg["cache_snapshot"],
                              command=cfg["command"], toolchain=version.decode().strip(),
                              checks=sorted(identity.get("native", cfg["checks"])))))
        return 0
    prepared = json.loads(ticket.read_text())
    native = prepared.pop("native", None)
    require(action == "verify" and prepared == identity, "fixture changed")
    if cfg["checks"] == "native":
        require(native, "missing native inventory")
        cfg["checks"] = native
    clean(root, directory, env, sample)
    result = verify(directory, cfg, env)
    clean(root, directory, env, sample)
    with (directory / "evidence" / "result.json").open("x") as stream:
        json.dump(dict(sample=sample, command=cfg["command"], result=result), stream)
    print(json.dumps(result))
    return int(result["command_exit"] != 0 or "fail" in result["checks"].values())


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1], json.load(sys.stdin)))
    except (ValueError, OSError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(f"replay fixture rejected: {error}")
