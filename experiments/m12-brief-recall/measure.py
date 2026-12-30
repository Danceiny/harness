#!/usr/bin/env python3
"""M12 brief recall measure (issue #260).

Standard library only. Never touches the real home or the network: a scratch HARNESS_HOME and
HOME per sample, and a loopback HTTP stand-in on an ephemeral port that imitates OpenViking's
published answer envelope (memories/resources/skills).

The sample is synthetic and labelled by construction: for each task, the stand-in returns the
fact the task needs (chosen by a word of the task's title) and one irrelevant hit. What the
numbers show is the wiring and the cost; they do not show a real OpenViking server's recall
quality (no such server was available here).

Usage: python3 experiments/m12-brief-recall/measure.py [path/to/harness] [--json path]
"""
import http.server, json, os, re, shutil, subprocess, sys, tempfile, threading, time

ARGS = []
OUT = None
i = 1
while i < len(sys.argv):
    if sys.argv[i] == "--json":
        OUT = sys.argv[i + 1]
        i += 2
        continue
    ARGS.append(sys.argv[i])
    i += 1

BIN = os.path.abspath(ARGS[0] if ARGS else
                       os.path.join(os.path.dirname(__file__), "../../target/debug/harness"))

# (task title, needed fact, irrelevant hit, word of the title that selects the sample,
#  whether the fact is also stored locally)
SAMPLES = [
    ("Add retry to the payment client",
     "Payment retries must carry an idempotency key",
     "Unrelated note about weekly reports", "retry", False),
    ("Make the exporter honour the page size",
     "The exporter's page-size table lives in docs/export.md",
     "Unrelated note about team dinners", "exporter", True),
    ("Rotate the staging API key",
     "Staging keys rotate every Monday at 09:00 UTC",
     "Unrelated note about office plants", "staging", True),
]

class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass
    def _json(self, payload):
        raw = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)
    def do_GET(self):
        self._json({"status": "ok"})
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length) or b"{}")
        query = body.get("query", "")
        memories = []
        for title, need, noise, key, _local in SAMPLES:
            if key in query:
                memories = [
                    {"uri": "viking://user/memories/needed", "score": 0.95, "abstract": need},
                    {"uri": "viking://user/memories/noise", "score": 0.4, "abstract": noise},
                ]
                break
        self._json({"status": "ok", "result": {"memories": memories, "resources": [], "skills": []}})

def run(cmd, cwd, env):
    return subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True)

def world(url, root):
    home, user, repo = os.path.join(root, "home"), os.path.join(root, "user"), os.path.join(root, "repo")
    os.makedirs(home); os.makedirs(user); os.makedirs(repo)
    env = dict(os.environ)
    env.update({
        "HARNESS_HOME": home, "HOME": user, "HARNESS_PROJECT": "",
        "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
        "OPENVIKING_API_KEY": "ov-key-measure", "OPENVIKING_CLI_CONFIG_FILE": "",
        "HARNESS_NOW": "2026-12-30T04:00:00Z", "HARNESS_PATIENCE": "600",
    })
    def git(*args):
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args],
                       cwd=repo, env=env, check=True, capture_output=True)
    git("init", "-q", "-b", "main")
    git("commit", "-q", "--allow-empty", "-m", "init")
    run([BIN, "setup", "--name", "ada"], repo, env)
    run([BIN, "init", "--verify", "true", "--id", "demo"], repo, env)
    git("add", "-A"); git("commit", "-q", "-m", "adopt")
    return env, repo, home

def engineer(env, home, url, recall_on):
    path = os.path.join(home, "engineers", "default", "engineer.toml")
    text = open(path).read()
    text = re.sub(r"\n?\[memory\]\n(recall_in_brief = (true|false)\n)?", "\n", text)
    text = re.sub(r"\n?\[memory\.openviking\][\s\S]*?(?=\n\[|\Z)", "\n", text)
    text += (f"\n[memory]\nrecall_in_brief = {'true' if recall_on else 'false'}\n"
             f"[memory.openviking]\nurl = \"{url}\"\ntimeout_seconds = 4\n")
    open(path, "w").write(text)

def p95(ts):
    ts = sorted(ts)
    return ts[min(len(ts) - 1, int(len(ts) * 0.95))]

def main():
    base = tempfile.mkdtemp(prefix="m12-measure-")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    url = f"http://127.0.0.1:{server.server_address[1]}"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    results = {"samples": len(SAMPLES), "modes": {}}
    for mode in ("default", "trimmed"):
        per_sample = []
        shown_on = shown_off = 0
        for index, (title, need, noise, key, local) in enumerate(SAMPLES):
            root = os.path.join(base, f"s{index}")
            env, repo, home = world(url, root)
            if local:
                run([BIN, "memory", "add", "--type", "project", "--name", f"m{index}", need], repo, env)
            run([BIN, "task", "new", title, "--dod", "x"], repo, env)
            engineer(env, home, url, False)
            off = run([BIN, "brief", "--mode", mode], repo, env).stdout
            engineer(env, home, url, True)
            on = run([BIN, "brief", "--mode", mode], repo, env).stdout
            recall = next((l for l in on.splitlines() if l.startswith("Recall: ")), "")
            in_on = need in on
            shown_on += int(in_on)
            shown_off += int(need in off)
            per_sample.append({
                "task": title,
                "local": local,
                "needed_shown_without_recall": need in off,
                "needed_shown_with_recall": in_on,
                "local_fact_repeated_in_recall": local and need in recall,
                "recall_line": recall,
            })
            shutil.rmtree(root, ignore_errors=True)
        # Timing: interleaved off/on runs in one world (warm caches), 15 each, wall clock.
        root = os.path.join(base, f"time-{mode}")
        env, repo, home = world(url, root)
        run([BIN, "task", "new", SAMPLES[0][0], "--dod", "x"], repo, env)
        paths = {False: None, True: None}
        def wire(on):
            write_engineer(env, home, url, on)
        times = {False: [], True: []}
        for on in (False, True):
            wire(on)
            run([BIN, "brief", "--mode", mode], repo, env)
        for i in range(15):
            for on in (False, True):
                wire(on)
                t0 = time.perf_counter()
                out = run([BIN, "brief", "--mode", mode], repo, env).stdout
                times[on].append((time.perf_counter() - t0) * 1000)
        # Hanging server: one that never answers must still yield a brief within the 500 ms cap.
        hang_url = "http://127.0.0.1:9"  # closed port: connection refused, immediate — use a hung socket instead
        hang = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        hang_url = f"http://127.0.0.1:{hang.server_address[1]}"
        hang_ready = threading.Event()
        def hang_forever():
            conn, _ = hang.socket.accept()
            hang_ready.set()
            threading.Event().wait(30)
        threading.Thread(target=hang_forever, daemon=True).start()
        wire_hang = lambda: (write_engineer(env, home, hang_url, True))
        wire_hang()
        hang_out = []
        hang_brief = ""
        for _ in range(5):
            t0 = time.perf_counter()
            r = run([BIN, "brief", "--mode", mode], repo, env)
            hang_out.append((time.perf_counter() - t0) * 1000)
            hang_brief = r.stdout
        hang_ok = "Task in hand:" in hang_brief and "Recall:" not in hang_brief
        results["modes"][mode] = {
            "needed_shown_with_recall": shown_on,
            "needed_shown_without_recall": shown_off,
            "needed_shown_rate": round(shown_on / len(SAMPLES), 3),
            "local_facts_repeated_in_recall": sum(1 for p in per_sample if p["local_fact_repeated_in_recall"]),
            "p95_ms_without_recall": round(p95(times[False]), 1),
            "p95_ms_with_recall": round(p95(times[True]), 1),
            "p95_added_ms": round(p95(times[True]) - p95(times[False]), 1),
            "hanging_server_p95_ms": round(p95(hang_out), 1),
            "hanging_server_brief_keeps_task_and_omits_recall": hang_ok,
            "per_sample": per_sample,
        }
        shutil.rmtree(root, ignore_errors=True)
    server.shutdown()
    shutil.rmtree(base, ignore_errors=True)
    text = json.dumps(results, indent=2, ensure_ascii=False)
    if OUT:
        open(OUT, "w").write(text + "\n")
    print(text)

def write_engineer(env, home, url, recall_on):
    engineer(env, home, url, recall_on)

if __name__ == "__main__":
    main()
