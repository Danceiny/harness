#!/usr/bin/env python3
"""Tests for the ECO-02 shared-adapter rehearsal (experiments/eco-02, issue #91).

Covers: the versioned files parse; the stand-in adapter maps native Gemini / OpenCode events
into the lifecycle envelope harness reads; the offline drill holds for every scenario (worker 1
Gemini wiring, worker 2 OpenCode reuse on the same task, rollback, failure examples, upgrades,
deferral, cost table, decision); unknown values are never 0; pinned versions; the committed
drill.json matches the checker. Python 3 standard library only; runs in scratch directories only.

    python3 experiments/eco-02/test_eco02.py
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
STUB = HERE / "stub" / "bin" / "agent-hooks"
BRIDGE = HERE / "stub" / "opencode_plugin_bridge.py"
HARNESS = Path(os.environ.get("ECO02_HARNESS_BIN", str(ROOT / "target" / "debug" / "harness")))
DRILL_DIR = Path(os.environ.get("ECO02_DRILL_RESULTS", str(HERE / "results")))


def read_json(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def run_stub(harness: str, payload: dict, home: Path, extra=None):
    env = dict(os.environ)
    env.update({"HOME": str(home), "AGENT_HOOKS_HOME": str(home / ".agent-hooks"), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"})
    if extra:
        env.update(extra)
    proc = subprocess.run([sys.executable, str(STUB), "hook", "--harness", harness],
                          input=json.dumps(payload), capture_output=True, text=True, env=env)
    return proc.returncode, proc.stdout, proc.stderr


def write_hooks_json(home: Path):
    ah = home / ".agent-hooks"
    ah.mkdir(parents=True, exist_ok=True)
    hooks = {event: [{"command": f"{HARNESS} hook auto", "timeout": 30}]
             for event in ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop", "PreCompact", "SessionEnd"]}
    (ah / "hooks.json").write_text(json.dumps({"version": 1, "hooks": hooks}), encoding="utf-8")


def test_versioned_files_parse(case: str):
    for name in ("deferral.json", "upgrades.json", "minimal/config.json",
                 "samples/gemini/events.json", "samples/opencode/events.json",
                 "samples/author-interventions.json"):
        doc = read_json(HERE / name)
        assert isinstance(doc, dict) and doc.get("schema") or "schema" in doc or "record" in doc, name
    deferral = read_json(HERE / "deferral.json")
    assert deferral["record"]["schema"] == "harness.rsi014.deferral/v1"
    assert deferral["record"]["next_review_at"] < deferral["record"]["wait_cap_at"]
    assert deferral["timing"]["cases"][0]["costs"]["human_minutes"]["save"].get("unknown")
    upgrades = read_json(HERE / "upgrades.json")
    assert upgrades["relevant"]["affects_target_capability"] is True
    assert upgrades["unrelated"]["affects_target_capability"] is False
    return "6 versioned files parse; deferral has rsi-014 fields; upgrades split relevant/unrelated"


def test_stub_translates_gemini_native_events(case: str):
    home = Path(case) / "home"
    write_hooks_json(home)
    code, out, err = run_stub("gemini-cli", {"hook_event_name": "SessionStart", "session_id": "S-1",
                                             "cwd": case, "source": "startup"}, home)
    assert code == 0 and "Task in hand" in out or "No task in hand" in out or "[harness]" in out, (code, out[:200], err[:200])
    code, out, err = run_stub("gemini-cli", {"hook_event_name": "BeforeTool", "session_id": "S-1", "cwd": case,
                                             "tool_name": "run_shell_command",
                                             "tool_input": {"command": "git status"}}, home)
    assert code == 0, (code, out[:120], err[:120])
    return "gemini SessionStart returns a brief envelope; safe BeforeTool passes"


def test_stub_translates_opencode_plugin_events(case: str):
    home = Path(case) / "home"
    write_hooks_json(home)
    # opencode plugin bridge reads the manifest; write it pointing at the stub
    manifest = home / ".config" / "opencode" / "plugins" / "eco02-agent-hooks.json"
    manifest.parent.mkdir(parents=True, exist_ok=True)
    manifest.write_text(json.dumps({"plugin": "eco02-agent-hooks", "adapter": str(STUB), "bridge": str(BRIDGE)}), encoding="utf-8")
    env = {"HOME": str(home), "AGENT_HOOKS_HOME": str(home / ".agent-hooks"), "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
           "HARNESS_NOW": "2026-12-22T11:11:00Z"}
    proc = subprocess.run([sys.executable, str(BRIDGE)],
                          input=json.dumps({"type": "session.created", "properties": {"sessionID": "S-oc", "info": {"id": "S-oc"}, "source": "startup"}}),
                          capture_output=True, text=True, env=env)
    result = json.loads(proc.stdout)
    assert result["event"] == "session.created" and result["decision"] in ("allow", "block"), result
    return "opencode plugin bridge dispatches session.created through the same hooks.json entry"


def test_stub_maps_lifecycle_envelope_shape(case: str):
    # envelope_for is importable and produces the shape hooks::normalize_borrowed_payload reads
    sys.path.insert(0, str(STUB.parent))
    import importlib.util, importlib.machinery
    spec = importlib.util.spec_from_loader("eco02_stub", importlib.machinery.SourceFileLoader("eco02_stub", str(STUB)))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    env = module.envelope_for("gemini-cli", {"hook_event_name": "BeforeTool", "session_id": "S-1", "cwd": "/tmp/x",
                                             "tool_name": "run_shell_command", "tool_input": {"command": "ls"}})
    assert env["lifecycle"]["type"] == "PreToolUse", env
    assert env["lifecycle"]["data"]["tool_name"] == "run_shell_command", env
    assert env["context"]["cwd"] == "/tmp/x" and env["session_id"] == "S-1", env
    env2 = module.envelope_for("opencode", {"type": "tool.execute.before", "properties": {"sessionID": "S-2", "tool": "bash", "args": {"command": "ls"}}})
    assert env2["lifecycle"]["type"] == "PreToolUse" and env2["session_id"] == "S-2", env2
    unmapped = module.envelope_for("gemini-cli", {"hook_event_name": "UnknownEvent", "session_id": "S-1", "cwd": "/tmp/x"})
    assert unmapped is None
    return "lifecycle envelopes for Gemini BeforeTool and OpenCode tool.execute.before; unknown event unmapped"


def test_unknown_is_never_zero(case: str):
    drill = read_json(DRILL_DIR / "drill.json")
    cost = drill["cost"]
    assert cost["rows"]["independent"]["human_minutes"]["value"] is None
    assert cost["rows"]["reuse"]["human_minutes"]["value"] is None
    assert cost["payback"]["verdict"] == "unknown"
    assert drill["deferral"]["costs"]["human_minutes"]["save"].get("unknown")
    assert drill["author_interventions"]["author_minutes"].get("unknown")
    return "unknown stays null/unknown, never 0 (independent baseline, human minutes, payback, deferral)"


def test_pinned_versions(case: str):
    drill = read_json(DRILL_DIR / "drill.json")
    pinned = drill["pinned"]
    assert pinned["tools"]["gemini"]["version"] == "0.74.1"
    assert pinned["tools"]["opencode"]["version"] == "2.6.5"
    assert pinned["tools"]["opencode_plugin_api"]["version"] == "1.2.27"
    assert pinned["harness"]["version"].startswith("harness ")
    assert len(pinned["harness"]["sha256"]) == 64 and len(pinned["adapter"]["stub_sha256"]) == 64
    assert pinned["adapter"]["real_adapter_installed"] is False
    return "harness + gemini 0.74.1 + opencode 2.6.5 + plugin api 1.2.27 pinned; adapter is a labeled stand-in"


def test_committed_drill_has_every_scenario(case: str):
    drill = read_json(DRILL_DIR / "drill.json")
    checks = {c["name"]: c["ok"] for c in drill["checks"]}
    assert checks and all(checks.values()), [n for n, v in checks.items() if not v]
    names = " | ".join(checks)
    for needle in ("w1 integrate", "w1 stop refused", "w2 integrate", "w2 stop gate refuses",
                   "rollback remove", "vendor uninstall", "re-integrate", "failure: no adapter",
                   "failure: native payload", "failure: remove without a human channel", "failure: adapter install fails",
                   "upgrade: relevant", "upgrade: unrelated", "deferral", "cost table", "decision"):
        assert needle in names, f"missing scenario {needle!r} in {names}"
    return f"{len(checks)} drill checks pass across every scenario"


def test_check_results_passes(case: str):
    proc = subprocess.run([sys.executable, str(HERE / "check_results.py"), "--results", str(DRILL_DIR)],
                          capture_output=True, text=True)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    line = [l for l in proc.stdout.splitlines() if l.startswith("eco02 checks:")][-1]
    passed, total = line.split()[2].split("/")
    assert passed == total and int(total) >= 90, line
    return line


def test_replay_script_exists_and_is_posix(case: str):
    script = HERE / "replay_eco02.sh"
    assert script.is_file()
    proc = subprocess.run(["sh", "-n", str(script)], capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    text = script.read_text(encoding="utf-8")
    assert "eco02-replay-ok" in text, "replay script must print an assertable final line"
    return "replay_eco02.sh is valid POSIX shell and ends with an assertable line"


def test_fixture_ignores_bytecode(case: str):
    ignore = HERE / "fixture" / ".gitignore"
    assert ignore.is_file(), "fixture/.gitignore must ship with the fixture"
    lines = ignore.read_text(encoding="utf-8").splitlines()
    assert "__pycache__/" in lines and "*.pyc" in lines, lines
    run_py = (HERE / "run.py").read_text(encoding="utf-8")
    assert "PYTHONDONTWRITEBYTECODE" in run_py, "the drill env must stop python writing bytecode"
    return "fixture/.gitignore covers __pycache__/ and *.pyc; the drill env sets PYTHONDONTWRITEBYTECODE"


def test_drill_reruns_offline_and_matches_checks(case: str):
    if os.environ.get("ECO02_SKIP_RERUN") == "1":
        return "skipped: the replay script already ran the drill in this invocation"
    if not HARNESS.is_file():
        raise AssertionError(f"harness binary missing at {HARNESS}; build it first")
    scratch = Path(case) / "scratch"
    results = Path(case) / "results"
    # The limit is there for a drill that hangs. How long a sound one takes is the machine's: 137 s alone,
    # more than 300 s on the same Mac at load 45.
    proc = subprocess.run([sys.executable, str(HERE / "run.py"), "--scratch", str(scratch),
                           "--results", str(results)], capture_output=True, text=True, timeout=3600)
    assert proc.returncode == 0, proc.stdout[-500:] + proc.stderr[-500:]
    last = proc.stdout.strip().splitlines()[-1]
    assert last.startswith("eco02-drill-ok "), last
    check = subprocess.run([sys.executable, str(HERE / "check_results.py"), "--results", str(results)],
                           capture_output=True, text=True)
    assert check.returncode == 0, check.stdout + check.stderr
    fresh = read_json(results / "drill.json")
    committed = read_json(DRILL_DIR / "drill.json")
    assert fresh["schema"] == committed["schema"]
    # The committed drill is history: it was measured when a continued stop was still released.
    now = {f"{w} stop releases on stop_hook_active": f"{w} stop still refused with stop_hook_active" for w in ("w1", "w2")}
    assert [c["name"] for c in fresh["checks"]] == [now.get(c["name"], c["name"]) for c in committed["checks"]]
    assert all(c["ok"] for c in fresh["checks"])
    return last


def test_git_selection(case):
    from unittest.mock import patch
    import run
    with patch.object(run.sys, "platform", "linux"), patch.object(run.subprocess, "check_output") as call:
        assert run.selected_git() is None
        call.assert_not_called()
    with patch.object(run.sys, "platform", "darwin"):
        with patch.object(run.subprocess, "check_output", return_value=sys.executable + "\n"):
            assert run.selected_git() == sys.executable
        for invalid in ("git", str(Path(case) / "missing")):
            with patch.object(run.subprocess, "check_output", return_value=invalid):
                assert run.selected_git() is None
        with patch.object(run.subprocess, "check_output", side_effect=OSError):
            assert run.selected_git() is None
    return "only an executable absolute developer tool is selected on macOS"


TESTS = [
    test_git_selection,
    test_versioned_files_parse,
    test_stub_translates_gemini_native_events,
    test_stub_translates_opencode_plugin_events,
    test_stub_maps_lifecycle_envelope_shape,
    test_unknown_is_never_zero,
    test_pinned_versions,
    test_committed_drill_has_every_scenario,
    test_check_results_passes,
    test_replay_script_exists_and_is_posix,
    test_fixture_ignores_bytecode,
    test_drill_reruns_offline_and_matches_checks,
]


def main() -> int:
    tmp = tempfile.mkdtemp(prefix="eco02-test-")
    passed = 0
    failed_cases = []
    try:
        for test in TESTS:
            case = os.path.join(tmp, test.__name__)
            os.makedirs(case, exist_ok=True)
            try:
                message = test(case)
                passed += 1
                print(f"ok - {test.__name__}: {message}")
            except AssertionError as error:
                failed_cases.append(test.__name__)
                print(f"not ok - {test.__name__}: {error}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    total = passed + len(failed_cases)
    print(f"eco02 tests: {passed}/{total} passed")
    return 0 if not failed_cases else 1


if __name__ == "__main__":
    sys.exit(main())
