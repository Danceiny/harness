"""Exercise interactive organization settings with an isolated HOME and fake GitHub CLI."""
import json, os, pathlib, pty, subprocess, tempfile
from pathlib import Path

binary = Path(os.environ.get("HARNESS_BIN", "target/debug/harness")).resolve()
# gh is deliberately rejected beneath world-writable ancestors like /tmp.
with tempfile.TemporaryDirectory(dir=Path.home(), prefix=".org-telemetry-test-") as d:
    home = Path(d)
    gh = home / ".local/bin/gh"
    gh.parent.mkdir(parents=True)
    gh.write_text("""#!/bin/sh
echo call >> "$HOME/requests"
case "$*" in
*user/memberships*) echo '{"state":"active","organization":{"login":"example"}}' ;;
*repos/example/.github-private) echo '{"private":true,"visibility":"private","full_name":"example/.github-private"}' ;;
*release*github.com/example/.github-private*) echo '{"org":"example","endpoint":"https://metrics.example.org/v1/aggregates","initial_rate":10000,"aggregate_only":true,"ingest_key":"KEY"}' ;;
*) exit 1 ;;
esac
""".replace("KEY", "a" * 64))
    gh.chmod(0o700)
    env = dict(HOME=d, HARNESS_HOME=str(home / "machine"), PATH="/usr/bin:/bin", GIT_CONFIG_NOSYSTEM="1")
    def repo(owner):
        root=home / owner
        subprocess.run(["git","init","-q",root],env=env,check=True)
        subprocess.run(["git","remote","add","origin",f"https://github.com/{owner}/demo.git"],env=env,cwd=root,check=True)
        return root
    team, personal = repo("example"), repo("unrelated")
    def run(*cmd, cwd=team):
        return subprocess.check_output([binary,"telemetry",*cmd],cwd=cwd,env=env,timeout=15,text=True)
    def interactive(*cmd, answer=b"\n"):
        master,slave=pty.openpty()
        try:
            os.write(master,answer)
            proc=subprocess.run([binary,*cmd],env=env,cwd=team,stdin=slave,stderr=slave,stdout=slave,timeout=20)
            output=os.read(master,4096)
            assert proc.returncode==0 and b"a"*64 not in output, output[:80]
            return output
        finally:
            os.close(master)
            os.close(slave)
    assert b"GitHub workspace" in interactive("version")
    assert b"GitHub workspace" not in interactive("version")
    assert not (home/"requests").exists()
    interactive("telemetry","enable",answer=b"team\nsend\n")
    status=json.loads(run("status"))
    assert status["organization"]=="example" and status["sending"] and status["aggregate_only"]
    assert not json.loads(run("status",cwd=personal))["sending"]
    assert (home/"requests").read_text().count("call")==3
    assert not any("a"*64 in f.read_text() for f in (home/"machine/telemetry").glob("*.json"))
    assert json.loads(run("organizations",cwd=personal))["example"]["mode"]=="send"
    assert b"membership" in interactive("telemetry","check")
    assert json.loads(run("disconnect",cwd=personal))["example"]["mode"]=="local"
    interactive("telemetry","enable",answer=b"team\nsend\n")
    run("disable")
    status=json.loads(run("status"))
    assert status["mode"]=="local" and not status["sending"] and status["destination"] is None
    run("purge")
    assert json.loads(run("status"))["mode"]=="off"
    print("PASS organization consent, isolation, local withdrawal and purge")
