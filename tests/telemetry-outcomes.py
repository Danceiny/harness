"""Real binary with temporary project, no network or human consent."""
import json, os, subprocess, tempfile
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
    run('telemetry','off')
    run('version')
    assert not json.loads(run('telemetry','preview'))['local']
print('PASS command, request, MCP, invalid usage, privacy and off-mode')
