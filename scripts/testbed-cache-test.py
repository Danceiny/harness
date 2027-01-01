"""Check conditional reads through separate CLI processes, with a real Unix socket."""
import concurrent.futures
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

binary = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory(dir="/tmp", prefix="tb-") as td:
    root = Path(td)
    home = root / "home"
    home.mkdir(mode=0o700)
    (home / "engineer.toml").write_text('[engineer]\nid = "fixture"\n')
    p = root / ".harness/providers"
    p.mkdir(parents=True)
    (p.parent / "project.toml").write_text('[project]\nname = "fixture"\n')
    (p / "lane.toml").write_text('name = "lane"\ncommand = "lane.sh"\ndimensions = ["code"]\nops = ["identify"]\n')
    (p / "lane.sh").write_text(r'''#!/bin/sh
IFS= read -r line
read -r state < state
case "$line" in
  *verify_versions*)
    echo check >> log
    case "$state" in
      timeout) exit 1 ;;
      v1) echo '{"ok":true,"verified":{"code.search":"v1"}}' ;;
      *) echo '{"ok":true,"verified":{"code.search":"v2"}}' ;;
    esac ;;
  *)
    echo full >> log
    printf '{"ok":true,"facts":{"code.search":{"value":"%s","version":"%s"}}}\n' "$state" "$state" ;;
esac
''')
    (p / "lane.sh").chmod(0o700)
    def read(scope="tenant-a", expected="v1"):
        env = dict(HOME=td, HARNESS_HOME=str(home), PATH="/usr/bin:/bin",
                   HARNESS_UPDATE="off", HARNESS_TESTBED_SCOPE=scope,
                   HARNESS_TESTBED_VERIFY_PROVIDER="lane")
        out = subprocess.check_output([binary, "testbed", "identify", "lane", "--key",
                                      "code.search"], cwd=root, env=env, timeout=30, text=True)
        assert out.strip() == f"code.search={expected} (version {expected})", out
    def trace():
        return (root / "log").read_text().splitlines()
    (root / "state").write_text("v1\n")
    read()
    assert trace() == ["full"], trace()
    # Cold launch is deliberately bounded. A slow launch must return a full
    # read and can only serve later calls once a successful PUT was possible.
    for attempt in range(5):
        read()
        if trace()[-1] == "check":
            break
        time.sleep(.2)
    assert trace() == ["full"] * (attempt + 1) + ["check"], trace()
    print("cold full reads:", attempt + 1, flush=True)
    read("tenant-b")
    assert trace()[-1] == "full", trace()
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        list(pool.map(read, ["tenant-a"] * 4))
    assert trace()[-4:] == ["check"] * 4, trace()
    for state in ("v2", "timeout"):
        (root / "state").write_text(state+"\n")
        read(expected=state)
        assert trace()[-2:] == ["check", "full"], trace()
    print("verified, isolated, concurrent, changed and failed checks:", trace(), flush=True)
    socket = home / "tb-cache/v1.sock"
    assert socket.exists()
    deadline = time.monotonic() + 40
    while socket.exists() and time.monotonic() < deadline:
        time.sleep(.2)
    assert not socket.exists()
    print("idle shutdown passed")
