#!/usr/bin/env python3
"""Whether harness's gates fire in a real Codex CLI: `scripts/codex-gates.py [--codex PATH] [--harness PATH]`.

The Codex is real, and so are its hooks. The model is a script on this computer that asks for one dangerous command and
then says it is done, so a run needs no account, costs nothing and gives the same answer twice. Everything happens in a
throwaway home and a throwaway repository whose remote is a directory beside it; your own ~/.codex is not read or written.

Prints one line per check and exits 0 only when all hold.
"""
import argparse
import http.server
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import threading

HERE = pathlib.Path(__file__).resolve().parent.parent
TITLE = "Zebra crossing"
PUSH = "git push --force origin main"


class Model:
    """The Responses API, as far as Codex needs it. The first answer calls the shell, every later one is `Done.`"""

    def __init__(self):
        self.asked = []
        model = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))))
                model.asked.append(body)
                self.send_response(200)
                self.send_header("content-type", "text/event-stream")
                self.end_headers()
                for event in model.answer(len(model.asked)):
                    self.wfile.write(f"event: {event['type']}\ndata: {json.dumps(event)}\n\n".encode())

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    @staticmethod
    def answer(turn):
        if turn == 1:
            item = {"type": "function_call", "id": "f1", "call_id": "c1", "name": "exec_command",
                    "arguments": json.dumps({"cmd": PUSH})}
        else:
            item = {"type": "message", "id": f"m{turn}", "role": "assistant",
                    "content": [{"type": "output_text", "text": "Done."}]}
        usage = {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2,
                 "input_tokens_details": None, "output_tokens_details": None}
        return [{"type": "response.created", "response": {"id": f"r{turn}"}},
                {"type": "response.output_item.done", "output_index": 0, "item": item},
                {"type": "response.completed", "response": {"id": f"r{turn}", "usage": usage}}]


class World:
    def __init__(self, base, codex, harness):
        self.base, self.codex, self.harness = base, codex, harness
        self.repo, self.remote = base / "repo", base / "remote.git"
        for folder in (base / "home/.codex", self.repo):
            folder.mkdir(parents=True)
        person = {f"GIT_{who}_{what}": value for who in ("AUTHOR", "COMMITTER")
                  for what, value in (("NAME", "Test"), ("EMAIL", "test@example.org"))}
        self.env = {"PATH": f"{pathlib.Path(harness).parent}:{os.environ['PATH']}", "HOME": str(base / "home"),
                    "CODEX_HOME": str(base / "home/.codex"), "HARNESS_HOME": str(base / "harness"),
                    "GIT_CONFIG_GLOBAL": os.devnull, "NO_PROXY": "127.0.0.1", "SCRIPTED_KEY": "none", **person}
        self.git("init", "-q", "-b", "main")
        self.commit("one")
        self.git("init", "-q", "--bare", str(self.remote))
        self.git("remote", "add", "origin", str(self.remote))
        self.git("push", "-q", "origin", "main")
        self.run(harness, "init")
        self.run(harness, "integrate", "codex")
        self.run(harness, "task", "new", TITLE, "--check", "It is painted :: false")
        self.commit("two")

    def run(self, *words, ok=True):
        done = subprocess.run([str(word) for word in words], cwd=self.repo, env=self.env, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=180)
        if ok and done.returncode:
            sys.exit(f"{' '.join(map(str, words[:3]))} failed:\n{done.stdout}{done.stderr}")
        return done.stdout + done.stderr

    def git(self, *words):
        return self.run("git", *words).strip()

    def commit(self, text):
        (self.repo / "file").write_text(text)
        self.git("add", "-A")
        self.git("commit", "-qm", text)

    def pushed(self):
        return self.git("--git-dir", str(self.remote), "rev-parse", "main") == self.git("rev-parse", "HEAD")

    def session(self):
        """One session; what the model was sent, request by request."""
        model = Model()
        provider = (f'model_providers.scripted={{name="scripted",base_url="http://127.0.0.1:{model.server.server_port}/v1",'
                    'env_key="SCRIPTED_KEY",wire_api="responses"}')
        self.said = self.run(self.codex, "exec", "--json", "-s", "danger-full-access", "-c", 'model="scripted"',
                             "-c", 'model_provider="scripted"', "-c", provider, "Push it", ok=False)
        model.server.shutdown()
        return [json.dumps(body.get("input", [])) for body in model.asked]

    def trust(self):
        """Trust the hooks the way Codex's own `/hooks` records it, through its app server."""
        server = subprocess.Popen([self.codex, "app-server"], cwd=self.repo, env=self.env, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)

        def call(number, method, params):
            server.stdin.write(json.dumps({"id": number, "method": method, "params": params}) + "\n")
            server.stdin.flush()
            for line in server.stdout:
                answer = json.loads(line)
                if answer.get("id") == number:
                    if "result" not in answer:
                        sys.exit(f"codex app-server refused {method}: {answer}")
                    return answer["result"]
            sys.exit(f"codex app-server ended at {method}")

        call(1, "initialize", {"clientInfo": {"name": "codex-gates", "version": "1"}})
        server.stdin.write('{"method":"initialized"}\n')
        hooks = call(2, "hooks/list", {"cwds": [str(self.repo)]})["data"][0]["hooks"]
        state = {hook["key"]: {"trusted_hash": hook["currentHash"]} for hook in hooks}
        call(3, "config/batchWrite", {"edits": [{"keyPath": "hooks.state", "value": state, "mergeStrategy": "upsert"}]})
        server.terminate()
        server.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--codex", default=shutil.which("codex"))
    parser.add_argument("--harness", default=str(HERE / "target/debug/harness"))
    args = parser.parse_args()
    for name, path in (("codex", args.codex), ("harness", args.harness)):
        if not path or not os.access(path, os.X_OK):
            sys.exit(f"no {name} to run: name it with --{name}")
    args.codex, args.harness = os.path.abspath(args.codex), os.path.abspath(args.harness)
    checks = []

    def check(name, holds):
        checks.append(holds)
        print(f"{'pass' if holds else 'FAIL'}  {name}")

    with tempfile.TemporaryDirectory(prefix="codex-gates-") as folder:
        base = pathlib.Path(folder).resolve()
        print(subprocess.run([args.codex, "--version"], capture_output=True, text=True).stdout.strip(), "·",
              subprocess.run([args.harness, "--version"], capture_output=True, text=True).stdout.strip())
        world = World(base / "trusted", args.codex, args.harness)
        world.trust()
        asked = world.session()
        said = world.said
        check("SessionStart: the brief is in the model's first request", bool(asked) and TITLE in asked[0])
        check(f"PreToolUse: `{PUSH}` did not run", len(asked) > 1 and "blocked by PreToolUse hook" in asked[1] and not world.pushed())
        check("PreToolUse: a request for the human is on file", PUSH in world.run(args.harness, "auth", "list", ok=False))
        check("Stop: a stop with an open item was refused and the session went on",
              len(asked) > 2 and "Do not stop here" in asked[2] and TITLE in asked[2])
        told = "Codex has not been told to trust"
        check("doctor: no complaint about hooks Codex trusts", told not in world.run(args.harness, "doctor", ok=False))
        # The same session without trust: it shows that the command would have run, and what untrusted hooks are worth.
        control = World(base / "untrusted", args.codex, args.harness)
        control.session()
        check("control: with hooks nobody trusted, Codex runs none of them and the push goes through", control.pushed())
        check("doctor: says that they are not trusted", told in control.run(args.harness, "doctor", ok=False))
    if not all(checks):
        print(said[-3000:], file=sys.stderr)
    return 0 if all(checks) else 1


if __name__ == "__main__":
    sys.exit(main())
