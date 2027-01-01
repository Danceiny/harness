"""Check the shipped grammar, including runnable parents and fixed actions."""
import json, pathlib, sys, re
root = pathlib.Path(__file__).resolve().parents[1]
path = root / 'telemetry/registry.json'
registry = json.loads(path.read_text())
cli = (root / 'rust/src/cli.rs').read_text()
paths = {line.split('\t')[0] for line in (root / 'rust/command-line.txt').read_text().splitlines()}
groups = set(re.findall(r'entry\(\s*&mut all,\s*"([^"]+)",\s*"(?:[^"\\]|\\.)*",\s*true\b',cli))
actions = {'self': 'path update changes rollback refresh trial vouch'.split(),
           'hook': re.findall(r'"([^"]+)"',cli.split('const HOOK_EVENTS:')[1].split('];')[0])}
ops = {p for p in paths - groups - {'harness'} if p.split()[0]!='telemetry'}
ops.update(k+' '+a for k,v in actions.items() for a in v)
keys = {'op_'+re.sub('[ -]', '_', p) for p in ops}
assert len(keys)==len(ops), 'Operation names must not collide'
old = set(registry['features'])
if '--write' in sys.argv:
    registry['features']=sorted({f for f in old if not f.startswith('op_')} | keys)
    path.write_text(json.dumps(registry,indent=2)+'\n')
else:
    assert keys=={k for k in old if k.startswith('op_')}, 'Review operation changes and run python3 telemetry/coverage.py --write'
    assert all(k.split()[0] in old for k in ops)
print(len(ops),'registered operations including fixed actions')
