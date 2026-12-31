"""Exercise a disposable Opencode server with two imported completed assistant turns.

Set OPENCODE_BIN to the absolute executable path if it is not on PATH.
Build the debug binary first. Pass --terminal to test the terminal on resume
or --live to start verification after the original reply is already visible.
Use --telemetry-local to check isolated counters without enabling uploads.
Use Python 3.11+ for terminal checks. No model calls or real profiles.
"""
import json
import pty
import re
import select
import termios
import os
from pathlib import Path
import shutil
import socket
import subprocess as sp
import sys
import tempfile
import time
from http.client import HTTPConnection

ROOT = Path(__file__).resolve().parents[1]
OC = os.environ.get("OPENCODE_BIN") or shutil.which("opencode")
CLI = Path(os.environ.get("HARNESS_BIN") or ROOT / "target/debug/harness").resolve()


def fixture(home, label):
    now = int(time.time() * 1000)
    sid = "ses_" + label * 26
    user = "msg_" + label * 25 + "1"
    answer = "msg_" + label * 25 + "2"
    model = {"providerID": "fixture", "modelID": "offline"}
    info = dict(id=sid, title="Followup " + label, slug="sample", projectID="global",
                directory=str(home), version="1.0.0", time=dict(created=now, updated=now))
    common = dict(sessionID=sid, agent="build")
    request = dict(**common, id=user, role="user", time=dict(created=now),
                   model=model)
    reply = dict(**common, **model, id=answer, parentID=user, role="assistant",
                 time=dict(created=now + 1, completed=now + 2), mode="build",
                 path=dict(cwd=str(home), root=str(home)), cost=0, finish="stop",
                 tokens=dict(input=0, output=0, reasoning=0, cache=dict(read=0, write=0)))
    def message(meta, text):
        part = dict(id="prt_" + meta["id"][4:], messageID=meta["id"],
                    sessionID=sid, type="text", text=text)
        return dict(info=meta, parts=[part])
    messages = [message(request, "How many?"), message(reply, "Three as of 10:00.")]
    f = home / (label + ".json")
    f.write_text(json.dumps(dict(info=info, messages=messages)))
    return f, sid, answer


def check_terminal(home, env, port, session, enqueue=None):
    master, slave = pty.openpty()
    termios.tcsetwinsize(slave, (48, 160))
    proc = sp.Popen([OC, "attach", f"http://127.0.0.1:{port}", "--pure", *([] if enqueue else ["--mini"]),
                     "--session", session, "--dir", str(home)], cwd=home,
                    env=dict(env, TERM="xterm-256color"), stdin=slave, stdout=slave,
                    stderr=slave, start_new_session=True)
    os.close(slave)
    buf = b""
    try:
        deadline = time.monotonic() + 45
        started = False
        while time.monotonic() < deadline and proc.poll() is None:
            if not select.select([master], [], [], .25)[0]:
                continue
            chunk = os.read(master, 8192)
            if not chunk:
                break
            buf += chunk
            plain = re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b"", buf)
            if enqueue and not started and b"Three as of 10:00." in plain:
                print("Original answer visible. Enqueuing without terminal input.")
                enqueue()
                started = True
            if b"Two blockers remain." in plain and b"Three as of 10:00." in plain:
                print("OpenCode terminal rendered both the original and the new part.")
                return
        raise AssertionError((started, repr(buf[-600:])))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait()
        os.close(master)


def test(home):
    env = dict(HOME=str(home), TMPDIR=str(home), PATH=str(Path(sys.executable).parent) + os.pathsep + os.defpath,
               OPENCODE_DISABLE_MODELS_FETCH="true", OPENCODE_DISABLE_AUTOUPDATE="true",
               OPENCODE_DISABLE_EXTERNAL_SKILLS="true", HARNESS_HOME=str(home / "private"))
    def run(*cmd, payload=None):
        proc = sp.run(cmd, input=json.dumps(payload) if payload else "", text=True,
                      cwd=home, env=env, capture_output=True, timeout=60)
        if proc.returncode:
            raise RuntimeError((proc.stderr + proc.stdout)[-800:])
        return proc.stdout
    print("OpenCode", run(OC, "--version").strip())
    run(CLI, "init", "--id", "demo", "--name", "Demo")
    if "--telemetry-local" in sys.argv:
        run(CLI, "telemetry", "local")
    sessions = []
    for label in ("a", "b"):
        f, sid, answer = fixture(home, label)
        print(run(OC, "import", "--pure", str(f)).strip())
        sessions.append((sid, answer))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    def get(endpoint):
        api = HTTPConnection("127.0.0.1", port, timeout=15)
        try:
            api.request("GET", endpoint)
            res = api.getresponse()
            data = res.read()
            assert res.status == 200, (res.status, data[:300])
            return json.loads(data)
        finally:
            api.close()
    with (home / 'log').open('w') as log:
        server = sp.Popen([OC, "serve", "--pure", "--hostname", "127.0.0.1", "--port", str(port)],
                          cwd=home, env=env, stdout=log, stderr=log)
    try:
        for _ in range(300):
            if server.poll() is not None:
                raise RuntimeError((home / 'log').read_text()[-400:])
            if f"listening on http://127.0.0.1:{port}" in (home / 'log').read_text():
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("server not ready")
        def message(index):
            sid, answer = sessions[index]
            return get(f"/session/{sid}/message/{answer}")
        original = [message(0), message(1)]
        sid, answer = sessions[0]
        fdir = home / "private/engineers/default/projects/demo/followup"
        fdir.mkdir(parents=True, exist_ok=True)
        adapter = fdir / "adapter"
        shutil.copy(ROOT / "examples/followup-host-opencode.py", adapter)
        adapter.chmod(0o700)
        source = dict(session=sid, question=answer, source="fixture", revision=1)
        obs = dict(**source, text="Two blockers remain.", allow=True, major=False)
        config = fdir / "opencode-followup.json"
        config.write_text(json.dumps(dict(port=port, observations=[obs])))
        def worker(op):
            return json.loads(run(CLI, "followup", "request",
                                 payload=dict(op="worker." + op, host="opencode", **source)))
        result = {}
        def enqueue():
            result.update(worker("enqueue"))
        if "--live" in sys.argv:
            check_terminal(home, env, port, sid, enqueue)
        else:
            enqueue()
        assert result["started"], result
        for _ in range(350):
            if len(message(0)["parts"]) == 2:
                break
            time.sleep(0.1)
        current = message(0)
        if len(current["parts"]) != 2:
            print(worker("inbox"))
            event = dict(**source, host="opencode", action="verify", id=result["id"], major=False)
            sp.run([adapter], env=dict(env, HARNESS_FOLLOWUP=json.dumps(event)), check=True)
            raise AssertionError("delivery timed out")
        assert current["parts"][0] == original[0]["parts"][0]
        assert current["parts"][1]["text"] == "Harness update · Two blockers remain."
        assert current["info"]["role"] == "assistant"
        assert worker("enqueue")["duplicate"]
        assert message(0) == current and message(1) == original[1]
        print("A received exactly one supplement, B unchanged.", worker("inbox"))
        if "--telemetry-local" in sys.argv:
            # The server records "accepted". Only the terminal observer
            # above can verify actual rendering. Allow the worker to finish.
            deadline = time.monotonic() + 30
            while True:
                preview = json.loads(run(CLI, "telemetry", "preview"))
                assert preview["mode"] == "local" and not preview["sending"]
                assert not any(preview[k] for k in ("pending", "queued", "today", "breakdown"))
                counters = preview["local"]
                if counters.get("followup/accepted") or time.monotonic() >= deadline:
                    break
                time.sleep(.2)
            print("local", counters)
            assert counters.get("followup/queued") == counters.get("followup/accepted") == 1
            assert not counters.get("followup/shown")
            assert not any(token in json.dumps(preview) for token in (sid, answer, str(home), "fixture"))
        if "--terminal" in sys.argv:
            check_terminal(home, env, port, sid)

    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except sp.TimeoutExpired:
            server.kill()
            server.wait()


if __name__ == "__main__":
    if not OC:
        raise SystemExit("Set OPENCODE_BIN to the OpenCode executable")
    with tempfile.TemporaryDirectory(prefix="followup-host-") as tmp:
        test(Path(tmp).resolve())
