"""Whether two harness binaries judge commands alike: python3 authdiff.py OLD NEW SCRATCH_DIR

The commands are those of the golden corpus and every string with a space in the sources that read commands. Each goes
to `auth check` and to the `pre-tool` hook, and names of connector tools made of the words of the policy go to the hook.
SCRATCH_DIR is emptied, and is the same for both, since it enters the output.
"""
import json,re,subprocess,os,glob,concurrent.futures as cf,sys
from pathlib import Path
R=str(Path(__file__).resolve().parents[2]/'rust')
cmds=set()
for f in glob.glob(R+'/tests/golden/cases/*.json'):
    d=json.load(open(f)); d=d if isinstance(d,list) else d['cases']
    for c in d:
        for s in c.get('steps',[]):
            a=s.get('argv',[])
            if a[:2]==['auth','check'] and '--' in a: cmds.add(tuple(a[a.index('--')+1:]))
            try: j=json.loads(s.get('stdin') or ''); t=j.get('tool_input',{}).get('command'); 
            except Exception: t=None
            if t: cmds.add(('SH',t))
golden=len(cmds)
for f in ['auth.rs','shell.rs','hooks.rs','tripwires.rs','remote.rs','boundaries.rs']:
    s=open(f'{R}/src/{f}').read()
    for m in re.finditer(r'"((?:[^"\\\n]|\\.){3,300})"',s):
        try: t=json.loads('"'+m.group(1).replace("\\'","'")+'"')
        except Exception: continue
        if ' ' in t and '\0' not in t: cmds.add(('SH',t))
commands=len(cmds)
services='gmail outlook sendgrid slack teams telegram lark GitHub gitlab stripe PayPal wise linear notion'.split()
verbs='send_message list_messages create_draft reply post-message publish message_create create_message send_draft'.split()+\
    'merge_pull_request accept-merge-request enable_pr_auto_merge get_pr create_refund list_refunds send_money Transfer search'.split()
for s in services:
    for v in verbs: cmds.add(('TOOL',f'mcp__{s}__{v}'))
for t in ['Bash','Read','Edit','WebFetch','MCP__SLACK__SEND_MESSAGE','mcp__\u212a__send','mcp__slac\u212a__send','xmcp__gmail__send','mcp__gmail__\u017fend']: cmds.add(('TOOL',t))
cmds=sorted(cmds); print('commands',commands,'from golden',golden,'tools',len(cmds)-commands)
import shutil
bins=[os.path.abspath(b) for b in sys.argv[1:3]]; h=os.path.join(os.path.abspath(sys.argv[3]),'authdiff')
from collections import Counter
def run(b,c):
    env={'HOME':h,'HARNESS_HOME':h+'/h','PATH':'/usr/bin:/bin','TZ':'UTC','LANG':'en_US.UTF-8','HARNESS_NOW':'2026-12-26T12:00:00Z'}
    kw=dict(text=True,capture_output=True,env=env,cwd=h+'/w')
    n=lambda x: re.sub(r'(R-\d{8}-)[0-9a-f]+','\\1ID',x)
    if c[0]=='SH':
        ev=json.dumps({'session_id':'s','cwd':h+'/w','hook_event_name':'PreToolUse','tool_name':'Bash','tool_input':{'command':c[1]}})
        rs=[subprocess.run([b,'hook','pre-tool','--agent','claude'],input=ev,**kw),subprocess.run([b,'auth','check','--',c[1]],stdin=subprocess.DEVNULL,**kw)]
    elif c[0]=='TOOL':
        ev=json.dumps({'session_id':'s','cwd':h+'/w','hook_event_name':'PreToolUse','tool_name':c[1],'tool_input':{'to':'a@example.com','file_path':h+'/w/x'}})
        rs=[subprocess.run([b,'hook','pre-tool','--agent','claude'],input=ev,**kw)]
    else: rs=[subprocess.run([b,'auth','check','--',*c],stdin=subprocess.DEVNULL,**kw)]
    return [(r.returncode,n(r.stdout),n(r.stderr)) for r in rs]
res=[]
for b in bins:
    shutil.rmtree(h,ignore_errors=True); os.makedirs(h+'/w'); subprocess.run(['git','init','-q',h+'/w'])
    with cf.ThreadPoolExecutor(4) as ex: res.append(list(ex.map(lambda c: run(b,c),cmds)))
bad=[(c,a,x) for c,a,x in zip(cmds,*res) if a!=x]
for c,a,x in bad[:6]: print('DIFF',c,'\n old',str(a)[:700],'\n new',str(x)[:700])
print('different',len(bad),'last exit codes',dict(Counter(a[-1][0] for a in res[0])))
sys.exit(bool(bad))
