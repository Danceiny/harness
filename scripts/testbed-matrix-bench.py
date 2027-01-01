"""Run real resolution with a disposable provider for every matrix cell."""
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

binary = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory(dir="/tmp", prefix="matrix-") as td:
    root = Path(td)
    env = dict(PATH="/usr/bin:/bin", HOME=td, HARNESS_HOME=str(root/"home"),
               HARNESS_UPDATE="off", HARNESS_PATIENCE="600")
    def run(*args, jobs=1):
        result = subprocess.run([binary,*args], cwd=root,text=True,stdout=subprocess.PIPE,
                 env=dict(env, HARNESS_TESTBED_JOBS=str(jobs)), timeout=360)
        assert result.returncode == 0, result.stdout
        return result.stdout
    p = root / ".harness/providers"
    p.mkdir(parents=True)
    (p / "lane.toml").write_text('name = "lane"\ncommand = "read.sh"\ndimensions = ["code"]\nops = ["identify"]\n')
    script = p / "read.sh"
    script.write_text(r'''#!/bin/sh
IFS= read -r request
value=${request##*\"code.app\":\"}
value=${value%%\"*}
case "$request" in *\"cell\"*) ;; *) value=v0 ;; esac
echo "$value" >> reads
printf '{"ok":true,"facts":{"code.app":{"value":"%s","version":"1"}}}\n' "$value"
''')
    script.chmod(0o700)
    for count in (1,10,100):
        values = [f"v{i}" for i in range(count)]
        (p.parent / "project.toml").write_text('[project]\nname="matrix"\n[[dod.item]]\nid="fixture"\ntext="check"\nrun="true"\nprovider="lane"\n[dod.item.env]\n"code.app"={one_of='+json.dumps(values)+'}\n')
        if count == 1:
            run("task","new","benchmark","--goal","check","--due","1d","--dod","all cells")
        for jobs in (1,4):
            (root/"reads").write_text("")
            start = time.monotonic()
            output = run("testbed","resolve",jobs=jobs)
            elapsed = time.monotonic()-start
            reads = (root/"reads").read_text().splitlines()
            assert sorted(values)==sorted(reads) and "ready" in output, (reads,output)
            print(json.dumps(dict(cells=count,jobs=jobs,seconds=elapsed,output=output)),flush=True)
