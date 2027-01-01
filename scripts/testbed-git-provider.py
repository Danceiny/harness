#!/usr/bin/env python3
"""Serve code.head for one explicitly selected local checkout. No credentials."""
import argparse
import json
import os
from pathlib import Path
import socketserver
import stat
import subprocess
import threading
import time


class Server(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True
    request_queue_size = 16


class Reader(socketserver.StreamRequestHandler):
    def handle(self):
        server = self.server
        self.connection.settimeout(35)
        with server.lock:
            server.count += 1
            connection = server.count
        while True:
            raw = self.rfile.readline(262145)
            if not raw or not raw.endswith(b"\n"):
                return
            r = json.loads(raw)
            if not (r.get("v") == 1 and r.get("op") == "identify"
                    and r.get("provider") == server.name and r.get("keys") == ["code.head"]
                    and not r.get("instance") and not r.get("params")):
                answer = dict(ok=False, code="unsupported", error="expected a single code.head read")
            else:
                try:
                    rev = subprocess.check_output(
                        ["git", "-C", server.repo, "rev-parse", "--verify", "HEAD"],
                        env=dict(PATH="/usr/bin:/bin", GIT_CONFIG_NOSYSTEM="1",
                                 GIT_OPTIONAL_LOCKS="0"), text=True, timeout=10).strip()
                    answer = dict(ok=True, facts={"code.head": dict(value=rev, version=rev)})
                    print(json.dumps(dict(connection=connection, revision=rev,
                                          monotonic=time.monotonic())), flush=True)
                except subprocess.SubprocessError:
                    answer = dict(ok=False, code="unavailable", error="cannot read HEAD")
            self.wfile.write(json.dumps(answer).encode() + b"\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo", type=Path)
    parser.add_argument("--name", default="githead")
    args = parser.parse_args()
    if not args.name.isascii() or not args.name.isalnum():
        parser.error("use an alphanumeric name")
    home = Path(os.environ["HARNESS_HOME"]).resolve(strict=True)
    if not home.is_dir() or home.stat().st_uid != os.geteuid() or home.stat().st_mode & 0o022:
        parser.error("use a private HARNESS_HOME")
    directory = home
    for part in ("tb-cache", "providers"):
        directory /= part
        directory.mkdir(mode=0o700, exist_ok=True)
        info = directory.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o077:
            parser.error("unsafe provider directory")
    sock = directory / (args.name + ".sock")
    with Server(str(sock), Reader) as server:
        sock.chmod(0o600)
        server.repo = args.repo.resolve(strict=True)
        server.name = args.name
        server.count = 0
        server.lock = threading.Lock()
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
        finally:
            sock.unlink(missing_ok=True)


if __name__ == "__main__":
    main()
