"""Compare the same L1 stream operation with telemetry off vs local. Scratch homes only."""
from pathlib import Path
import hashlib, time, tempfile, os, subprocess, json, math, contextlib
binary=Path(os.environ.get('HARNESS_BIN','target/debug/harness')).resolve()
print(json.dumps(dict(sha256=hashlib.sha256(binary.read_bytes()).hexdigest(),unit='ms',build=str(binary.name),label='synthetic L1 stream operation; no model, GUI or network')))
def send(proc,payload):
    start=time.monotonic_ns()
    proc.stdin.write(json.dumps(payload)+'\n')
    proc.stdin.flush()
    result=json.loads(proc.stdout.readline())
    elapsed=(time.monotonic_ns()-start)/1e6
    assert result['ok'],result
    return elapsed
with tempfile.TemporaryDirectory(prefix='local-telemetry-bench-') as tmp, contextlib.ExitStack() as stack:
    procs={}
    for mode in ('off','local'):
        home=Path(tmp)/mode
        (home/'.harness').mkdir(parents=True)
        (home/'.harness/project.toml').write_text('[project]\nid="demo"\nname="demo"\n')
        env=dict(HOME=str(home),TMPDIR=str(home),PATH=os.defpath,HARNESS_HOME=str(home/'private'),GIT_CONFIG_GLOBAL='/dev/null')
        subprocess.run([binary,'telemetry',mode],env=env,cwd=home,capture_output=True,check=True,timeout=20)
        proc=stack.enter_context(subprocess.Popen([binary,'followup','stream'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,cwd=home,env=env))
        stack.callback(proc.terminate)
        procs[mode]=proc
        item=dict(env='demo',id='sample',version='v1')
        send(proc,dict(**item,op='record',observed=1798400000,detail='sample',evidence='demo'))
        send(proc,dict(op='bind',host='cli',session='s',task='t',answer='a',items=[dict(claim='sample',facts=[item])]))
    data=dict(off=[],local=[])
    for i in range(105):
        for key in (('off','local') if i%2 else ('local','off')):
            t=send(procs[key],dict(op='expand',host='cli',session='s',position=1))
            if i>=5: data[key].append(t)
    # A reader can lag the stream. Close stdin and wait for the writer to drain.
    for proc in procs.values():
        proc.stdin.close()
        assert proc.wait(timeout=15) == 0
    metrics=json.loads(subprocess.check_output([binary,'telemetry','preview'],env=env,cwd=home,text=True,timeout=20))
    assert metrics['local']['followup/l1_hit']==105 and not metrics['sending']
    print(json.dumps(data))
    q=lambda k,p:sorted(data[k])[math.ceil(p*100)-1]
    print(json.dumps({k:dict(n=len(data[k]),p50=q(k,.50),p95=q(k,.95)) for k in data}))

    # A stream opened before revocation may never contribute to the new period.
    with subprocess.Popen([binary,'followup','stream'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,cwd=home,env=env) as proc:
        query=dict(op='expand',host='cli',session='s',position=1)
        send(proc,query)
        for mode in ('purge','local'):
            subprocess.run([binary,'telemetry',mode],env=env,cwd=home,check=True,capture_output=True,timeout=15)
        send(proc,query)
        proc.stdin.close()
        assert proc.wait(timeout=15)==0
    after=json.loads(subprocess.check_output([binary,'telemetry','preview'],env=env,cwd=home,text=True,timeout=20))
    assert not after['local'].get('followup/l1_hit'), after
