"""Real binary with temporary project, no network or human consent."""
import fcntl, json, os, subprocess, tempfile, time
from pathlib import Path

binary = Path(os.getenv('HARNESS_BIN','target/debug/harness')).resolve()
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    (home/'.harness').mkdir()
    (home/'.harness/project.toml').write_text('[project]\nid="demo"\nname="demo"\n')
    env = dict(HOME=tmp, TMPDIR=tmp, PATH=os.defpath, HARNESS_HOME=str(home/'private'),
               GIT_CONFIG_GLOBAL='/dev/null', HARNESS_NO_UPDATE='1')
    def run(*args, data='', ok=True):
        result = subprocess.run([binary,*args],input=data,text=True,cwd=home,env=env,
                                capture_output=True,timeout=40)
        assert (result.returncode==0)==ok, (args, result.stderr)
        return result.stdout
    run('telemetry','local')
    run('telemetry','outcome','--kind','private-customer',ok=False)
    for kind in ['idea', 'delivered', 'trial', 'sale', 'feedback_applied', 'helpful', 'unhelpful', 'rework_7d', 'stable_7d', 'human_0m', 'human_1_15m', 'human_16_60m', 'human_gt_60m']:
        run('telemetry','outcome','--kind',kind)
        assert json.loads(run('telemetry','preview'))['local']['mission/outcome_'+kind]==1
    assert 'private-customer' not in run('telemetry','preview')
    # Holding the prompt open must not stall commands or undo concurrent withdrawal.
    import pty, select
    master, slave = pty.openpty()
    try:
        with subprocess.Popen([binary,'telemetry','enable'], cwd=home, env=env,
                              stdin=slave,stdout=slave,stderr=slave) as prompt:
            try:
                text = b''
                while b'Enter to decline' not in text:
                    assert select.select([master],[],[],20)[0], text
                    text += os.read(master,4096)
                assert json.loads(run('telemetry','status'))['mode']=='local'
                run('telemetry','off')
                os.write(master,b'local\n')
                assert prompt.wait(timeout=20)!=0
                assert json.loads(run('telemetry','status'))['mode']=='off'
            finally:
                if prompt.poll() is None:
                    prompt.terminate()
    finally:
        os.close(master)
        os.close(slave)
    run('telemetry','local')
    run('task','list')
    run('task','show',ok=False)
    run('task','--private-invalid-argument',ok=False)
    frames = [{'op':'bind'},{'op':'private-unknown'},{'op':'lookup','env':'test','id':'private-key','version':'1'}]
    lines=run('followup','stream',data=''.join(json.dumps(f)+'\n' for f in frames)).splitlines()
    assert len(lines)==3 and all(not json.loads(line)['ok'] for line in lines)
    run('mcp','serve',data=json.dumps(dict(jsonrpc='2.0',id=1,method='tools/call',params=dict(name='private-tool')))+'\n')
    state=json.loads(run('telemetry','preview'))
    assert not state['sending'] and not state['pending'] and not state['today']
    assert 'private' not in json.dumps(state)
    counters=state['local']
    for key,n in {'task/attempts':2,'op_task_list/success':1,'op_task_show/failure':1,
                  'quality/usage_error':1,'followup/request_error':3,'followup/success':1,
                  'op_followup_stream/attempts':1,'mcp/request_error':1}.items():
        assert counters.get(key)==n,(key,counters)
    # A concurrent snapshot owns the statistics lock longer than the old
    # 200 ms timeout. A bind still replies immediately and is counted on drain.
    with (home/'private/telemetry/personal.json.lock').open('a') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX)
        with subprocess.Popen([binary,'followup','stream'],cwd=home,env=env,
                              stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as proc:
            proc.stdin.write('{"op":"bind"}\n')
            proc.stdin.flush()
            assert not json.loads(proc.stdout.readline())['ok']
            time.sleep(.4)
            fcntl.flock(lock,fcntl.LOCK_UN)
            proc.stdin.close()
            assert proc.wait(timeout=20)==0
    counters=json.loads(run('telemetry','preview'))['local']
    assert counters['followup/bind_error']==2 and counters['followup/request_error']==4,counters
    # A real board refresh can still own the writer when its navigation
    # receipt arrives. It runs independently of the UI response.
    with (home/'private/telemetry/personal.json.lock').open('a') as lock:
        fcntl.flock(lock,fcntl.LOCK_EX)
        with subprocess.Popen([binary,'telemetry','surface','--action','orca_section',
                               '--result','success'],cwd=home,env=env) as proc:
            time.sleep(.4)
            fcntl.flock(lock,fcntl.LOCK_UN)
            assert proc.wait(timeout=20)==0
    counters=json.loads(run('telemetry','preview'))['local']
    assert counters['ui_orca_section/success']==1,counters
    run('telemetry','off')
    run('version')
    assert not json.loads(run('telemetry','preview'))['local']
print('PASS command, request, MCP, invalid usage, privacy and off-mode')
