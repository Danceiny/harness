"""Best and median time of a hook for a line of 14,000 segments: long.py BIN..."""
import json,os,subprocess,sys,time,tempfile,statistics
lines={"aws s3 ls":" && ".join(f"aws s3 ls b{i}" for i in range(14000)),"echo":" && ".join(f"echo step{i}" for i in range(14000)),
 "mixed":" && ".join((f"git status f{i}",f"npm run t{i}",f"kubectl get p{i}",f"ls d{i}")[i%4] for i in range(14000))}
with tempfile.TemporaryDirectory() as h:
    w=h+"/w"; subprocess.run(["git","init","-q",w]); env={"HOME":h,"HARNESS_HOME":h+"/h","PATH":"/usr/bin:/bin"}
    for n,l in lines.items():
        e=json.dumps({"session_id":"s","cwd":w,"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":l}})
        t={b:[] for b in sys.argv[1:]}
        for _ in range(12):
            for b in t:
                a=time.perf_counter(); subprocess.run([b,"hook","pre-tool","--agent","claude"],input=e,text=True,capture_output=True,env=env,cwd=w); t[b].append((time.perf_counter()-a)*1e3)
        for b in t: print(f"{n:10} {os.path.basename(b):7} best {min(t[b]):6.1f} median {statistics.median(t[b]):6.1f} ms")
