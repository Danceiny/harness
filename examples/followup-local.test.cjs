// Exercise a fresh host process on every step, including duplicate receipts.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const {execFileSync} = require('node:child_process');

function host(t) {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), 'followup-local-'));
  t.after(() => fs.rmSync(home, {recursive:true, force:true}));
  const adapter = path.join(home, 'adapter');
  fs.copyFileSync(path.join(__dirname, 'followup-local.cjs'), adapter);
  const observations = [];
  const save = () => fs.writeFileSync(path.join(home, 'observations.json'), JSON.stringify(observations));
  const invoke = (e, action) => JSON.parse(execFileSync(process.execPath, [adapter], {
    env:{...process.env, HARNESS_FOLLOWUP:JSON.stringify({...e, action})}, encoding:'utf8'
  }));
  const deliver = (revision, fields={}) => {
    const e = {host:'local', session:'A', question:'q', source:'fact', revision,
      major:false, changes:1, id:(observations.length + 1).toString(16).padStart(48, '0'), ...fields};
    observations.push({...e, allow:true, text:'update ' + revision});
    save();
    assert.equal(invoke(e, 'deliver').status, 'accepted');
    return e;
  };
  return {
    deliver, invoke,
    revoke(e) { observations.find(o => o.id === e.id).allow = false; save(); },
    read(session='A') {
      return execFileSync(process.execPath, [adapter, '--read', session], {encoding:'utf8'})
        .split('\n').filter(Boolean).map(line => JSON.parse(line));
    }
  };
}

test('accepted ordinary revisions collapse on read, including delayed older revisions', t => {
  const h = host(t);
  const first = h.deliver(1);
  const second = h.deliver(2, {changes:2});
  assert.deepEqual(h.read(), [{question:'q',revision:2,changes:3,major:false,text:'update 2'}]);
  assert.equal(h.invoke(first, 'receipt').status, 'merged');
  assert.equal(h.invoke(first, 'deliver').status, 'merged');
  assert.equal(h.invoke(second, 'receipt').status, 'shown');
  const late = h.deliver(0);
  assert.deepEqual(h.read(), []);
  assert.equal(h.invoke(late, 'receipt').status, 'merged');
  h.deliver(3);
  assert.equal(h.read()[0].changes, 1);
});

test('retain every critical event, isolate questions and sessions, and deny revoked data', t => {
  const h = host(t);
  h.deliver(4);
  const critical = h.deliver(3, {major:true});
  h.deliver(2, {major:true});
  h.deliver(1);
  h.deliver(5, {question:'other'});
  h.deliver(6, {session:'B'});
  const revoked = h.deliver(7);
  h.revoke(revoked);
  assert.deepEqual(h.read().map(m => [m.revision,m.major,m.changes]).sort(),
    [[2,true,1],[3,true,1],[4,false,2],[5,false,1]]);
  assert.equal(h.invoke(critical, 'receipt').status,'shown');
  assert.equal(h.invoke(revoked, 'receipt').status,'denied');
  assert.deepEqual(h.read('B').map(m => m.revision),[6]);
  assert.deepEqual(h.read(),[]);
});
