"""Exercise interactive organization settings with an isolated HOME and fake GitHub CLI."""
import json, os, pty, select, subprocess, tempfile, time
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
    env = dict(HOME=d, HARNESS_HOME=str(home / "machine"), PATH="/usr/bin:/bin", GIT_CONFIG_NOSYSTEM="1", HARNESS_NO_UPDATE="1")
    def repo(owner):
        root=home / owner
        subprocess.run(["git","init","-q",root],env=env,check=True)
        subprocess.run(["git","remote","add","origin",f"https://github.com/{owner}/demo.git"],env=env,cwd=root,check=True)
        return root
    team, personal = repo("example"), repo("unrelated")
    def run(*cmd, cwd=team):
        return subprocess.check_output([binary,"telemetry",*cmd],cwd=cwd,env=env,timeout=40,text=True)
    def interactive(*cmd, answer=b"\n", extra_env=None, success=True, cwd=team):
        master,slave=pty.openpty()
        try:
            os.write(master,answer)
            # macOS can block a larger disclosure on an undrained terminal.
            output=bytearray()
            with subprocess.Popen([binary,*cmd],env={**env, **(extra_env or {})},cwd=cwd,
                                  stdin=slave,stderr=slave,stdout=slave) as proc:
                try:
                    deadline=time.monotonic()+40
                    while proc.poll() is None:
                        if time.monotonic()>deadline:
                            raise TimeoutError(("terminal", cmd, len(output)))
                        if select.select([master],[],[],0.05)[0]:
                            output.extend(os.read(master,4096))
                    while select.select([master],[],[],0)[0]:
                        output.extend(os.read(master,4096))
                finally:
                    if proc.poll() is None:
                        proc.terminate()
            assert (proc.returncode==0)==success and b"a"*64 not in output, (proc.returncode,output[-320:].replace(b"a"*64,b"<fixture>"))
            return output
        finally:
            os.close(master)
            os.close(slave)
    fresh = {"HARNESS_HOME":str(home/"fresh")}
    assert b"6/6" in interactive("telemetry","enable","--all",answer=b"y\n",extra_env=fresh)
    assert b"send" not in interactive("version",extra_env=fresh).lower()
    (home/"requests").unlink()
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
    # A separate checkout, even with the same remote, cannot inherit a project grant.
    sibling=repo("sibling")
    subprocess.run(["git","remote","set-url","origin","https://github.com/unrelated/demo.git"],cwd=sibling,env=env,check=True)
    def project(*args, **kw):
        return interactive("telemetry","project",*args,cwd=personal,**kw)
    project("--to","unknown",answer=b"y\n",success=False)
    project("--to","community",answer=b"n\n",success=False)
    assert not json.loads(run("status",cwd=personal))["sending"]
    assert b"6/6" in project(answer=b"example\ny\n")
    st=json.loads(run("status",cwd=personal))
    assert st["sending"] and st["project_only"] and st["organization"]=="example"
    assert not json.loads(run("status",cwd=sibling))["sending"]
    assert json.loads(run("disconnect",cwd=personal))["example"]["mode"]=="local"
    assert not json.loads(run("status",cwd=personal))["sending"]
    assert b"6/6" in project("--to","community",answer=b"y\n")
    st=json.loads(run("status",cwd=personal))
    assert st["sending"] and st["aggregate_only"] and not st["organization"] and st["destination"].startswith("https://harness-telemetry.")
    run("disable",cwd=personal)
    assert not json.loads(run("status",cwd=personal))["sending"]
    interactive("telemetry","enable",answer=b"team\nsend\n")
    run("disable")
    status=json.loads(run("status"))
    assert status["mode"]=="local" and not status["sending"] and status["destination"] is None
    run("purge")
    assert json.loads(run("status"))["mode"]=="off"
    print("PASS organization consent, isolation, local withdrawal and purge")

    # Start each case with just the fields persisted before category consent.
    # The retry/schedule guards keep this fake organization's queue offline.
    state_path=home/"machine/telemetry/github-example.json"
    day=int(time.time())//86400
    all_categories={"basic","operations","mission","surfaces","business","effort"}
    def legacy(extended=False, surfaces=False, mode="send"):
        rows=[dict(feature="version",metric="attempts",dimension="all",value="all",count=9)]
        if extended:
            rows.append(dict(rows[0],feature="op_version"))
        if surfaces:
            rows.append(dict(rows[0],feature="ui_orca_section"))
        body=dict(schema=2 if extended else 1, batch="b"*32, rows=rows, rate=10000, detail_rate=0)
        if extended:
            body["day"]=day-1
        queued=[dict(day=day-1,body=body)] if mode=="send" else []
        old=dict(mode=mode,generation=os.urandom(16).hex(),day=day,
                 totals={"version/attempts":20},pending=queued,
                 retry=9999999999,scheduled_until=9999999999,
                 extended_consent=extended, surface_consent=surfaces,
                 rate=10000,expires=day+1)
        if mode=="send":
            old["organization_url"]="https://metrics.example.org/v1/aggregates"
        state_path.write_text(json.dumps(old))
        return queued

    def scope(expected, reviewed=None):
        status=json.loads(run("status"))
        assert set(status["consent_categories"])==expected, status
        assert set(status["effective_categories"])==expected, status
        if reviewed is not None:
            assert status["category_reviewed"]==reviewed, status
        assert status["sending"] and status["organization"]=="example"
        return status

    # Existing opt-outs stay quiet even when entered from a real TTY.
    for mode in ("off","local"):
        legacy(mode=mode)
        assert b"send" not in interactive("version").lower()
        status=json.loads(run("status"))
        assert status["mode"]==mode and not status["sending"] and not status["effective_categories"]

    # No consent prompt in CI or pipes. Declining at the next human session
    # keeps the prior grant, local counts, pending batch ID and protocol.
    for extended in (False,True):
        queued=legacy(extended)
        original={"basic","operations","mission"} if extended else {"basic"}
        scope(original,False)
        assert b"send" not in interactive("version",extra_env={"CI":"1"}).lower()
        subprocess.run([binary,"version"],cwd=team,env=env,input=b"send\n",check=True,capture_output=True,timeout=30)
        scope(original,False)
        assert b"send" in interactive("version").lower()
        scope(original,True)
        assert b"send" not in interactive("version").lower()
        run("outcome","--kind","helpful")
        run("surface","--action","orca_section","--result","success")
        view=json.loads(run("preview"))
        assert view["queued"]==queued and view["local"]["version/attempts"]>20
        assert ("op_version/attempts/all/all" in view["today"])==extended
        assert not any(k.startswith("ui_") or "outcome_" in k for k in view["today"])

    # One action on a connected account. No stdin, no preselected shortcut.
    partial=b"team\nsend basic,operations,mission,surfaces\n"
    assert b"4/6" in interactive("telemetry","enable",answer=partial)
    assert json.loads(run("status"))["missing_categories"]==["business","effort"]
    interactive("telemetry","enable","--all",answer=b"",extra_env={"CI":"1"},success=False)
    assert len(json.loads(run("status"))["effective_categories"])==4
    profile_text=gh.read_text()
    gh.write_text(profile_text.replace("metrics.example.org","changed.example.org"))
    interactive("telemetry","enable","--all",answer=b"",success=False)
    gh.write_text(profile_text)
    assert b"6/6" in interactive("telemetry","enable","--all",answer=b"")
    assert scope(all_categories,True)["missing_categories"]==[]
    # No current task is an error, not a negative acceptance verdict.
    for argv, key in [(["done","--summary","a real result"],"op_done"),(["dod","check"],"op_dod_check")]:
        r=subprocess.run([binary,*argv],cwd=team,env=env,capture_output=True,timeout=40)
        assert r.returncode==1,(r.returncode,r.stderr[:100])
        diagnostic=json.loads(run("preview"))
        assert diagnostic["acceptance"][key]["other_errors"]==1
        assert diagnostic["today"][key+"/request_error/all/all"]==1
        assert not any(k.startswith(argv[0]+"/request_error/") for k in diagnostic["today"])
    run("disable")
    interactive("telemetry","enable","--all",answer=b"n\n",success=False)
    assert not json.loads(run("status"))["sending"]

    # Customers who already granted every class never have to renew.
    queued=legacy(True,True)
    assert b"send" not in interactive("version").lower()
    scope(all_categories)
    assert json.loads(run("preview"))["queued"]==queued

    # Expansion is prospective only. No automatic replay of prior local
    # history, no reinterpretation of the v1 batch as a dated v2 batch.
    queued=legacy()
    interactive("version",answer=b"send basic,operations\n")
    scope({"basic","operations"},True)
    assert b"send" not in interactive("version").lower()
    run("surface","--action","orca_section","--result","success")
    run("outcome","--kind","trial")
    run("outcome","--kind","human_0m")
    view=json.loads(run("preview"))
    assert view["queued"]==queued and view["local"]["version/attempts"]>20
    assert view["today"]["op_version/attempts/all/all"]>0
    assert not any(k.startswith(("ui_","mission/")) for k in view["today"])

    # A narrower choice must strip disallowed rows without changing the
    # batch identity, consent scope or independent personal settings.
    queued=legacy(True,True)
    interactive("telemetry","enable",answer=b"team\nsend basic\n")
    scope({"basic"},True)
    queued[0]["body"]["rows"]=queued[0]["body"]["rows"][:1]
    assert json.loads(run("preview"))["queued"]==queued
    assert not json.loads(run("status",cwd=personal))["sending"]
    interactive("telemetry","enable",answer=b"team\nsend basic,typo\n",success=False)
    scope({"basic"},True)

    # A still installed old desktop may read and rewrite only fields it knows.
    old_writer=json.loads(state_path.read_text())
    for field in ("consent_categories","org_categories","category_reviewed"):
        old_writer.pop(field,None)
    state_path.write_text(json.dumps(old_writer))
    scope({"basic"},True)
    assert b"send" not in interactive("version").lower()

    # An organization can cap the choices. A disallowed category must
    # reject the entire answer, not fall back to a broad default.
    full_profile=gh.read_text()
    gh.write_text(full_profile.replace('"initial_rate":10000', '"initial_rate":10000,"categories":["basic","surfaces"]'))
    interactive("telemetry","enable",answer=b"team\nsend basic,business\n",success=False)
    scope({"basic"},True)
    interactive("telemetry","enable",answer=b"team\nsend\n")
    limited=scope({"basic","surfaces"},True)
    assert set(limited["category_limit"])=={"basic","surfaces"}
    run("surface","--action","orca_section","--result","success")
    run("outcome","--kind","trial")
    daily=json.loads(run("preview"))["today"]
    assert "ui_orca_section/success/all/all" in daily
    assert not any(k.startswith("mission/") for k in daily)
    gh.write_text(full_profile)
    assert b"send" not in interactive("version").lower()
    scope({"basic","surfaces"},True)

    # The old full-form answer remains valid. Concurrent withdrawal wins
    # over a response to an already-open migration prompt.
    legacy()
    interactive("version",answer=b"send\n")
    scope(all_categories,True)
    legacy()
    master,slave=pty.openpty()
    try:
        with subprocess.Popen([binary,"version"],cwd=team,env=env,
                              stdin=slave,stdout=slave,stderr=slave) as prompt:
            try:
                output=bytearray()
                while b"send" not in output.lower():
                    assert select.select([master],[],[],20)[0], output[:80]
                    output.extend(os.read(master,4096))
                    assert prompt.poll() is None
                run("disable")
                os.write(master,b"send\n")
                assert prompt.wait(timeout=40)==0
            finally:
                if prompt.poll() is None:
                    prompt.terminate()
    finally:
        os.close(master)
        os.close(slave)
    status=json.loads(run("status"))
    assert status["mode"]=="local" and not status["sending"] and not status["effective_categories"]
    assert status["pending"]==0
    print("PASS category migration, restricted queue, inheritance and concurrent withdrawal")
