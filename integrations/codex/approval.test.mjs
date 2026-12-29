import { test } from 'node:test';
import assert from 'node:assert/strict';
import { approvalFlow } from './approval.mjs';

const id = 'R-20261222-abc123';
const pending = { version: 1, action: { id, what: 'Draft a PR' }, binding: 'a'.repeat(64),
  state: 'pending', next: 'host_choice' };

for (const [index, answer, state] of [[0,'approve','approved'],[1,'deny','denied']]) {
  test('one click and one write despite duplicate invocation and a lost receipt: '+answer, async () => {
    let card = pending, clicks = 0, writes = 0;
    const run = approvalFlow(async args => {
      if (args[0] === 'codex') return card;
      assert.deepEqual(args, ['codex-reply',id,answer,'--binding',pending.binding]);
      writes++;
      card = {...card, state, via:'channel:codex', once:true, next: index ? 'stop' : 'retry_exact_action'};
      throw Error('connection closed after write');
    }, ({buttons}) => { clicks++; return buttons[index]; });
    const first = run(id);
    assert.equal(first, run(id));
    assert.equal((await first).state,state);
    assert.equal((await run(id)).state,state);
    assert.deepEqual([clicks,writes],[1,1]);
  });
}
test('a red line is approved by what the human typed, never by the button alone', async () => {
  const red = {...pending, action:{...pending.action, level:'red', target:'publish'}};
  for (const [reply, sent] of [
    [({buttons}) => buttons[0], null],
    [({buttons}) => ({button:buttons[0]}), null],
    [({buttons}) => ({button:buttons[0], typed:' '}), null],
    [({buttons,target}) => ({button:buttons[0], typed:target}), ['approve','--target=publish']],
    [({buttons}) => ({button:buttons[0], typed:'--other'}), ['approve','--target=--other']],
    [({buttons}) => buttons[1], ['deny']],
  ]) {
    let card = red, written = null;
    const run = approvalFlow(async args => {
      if (args[0] === 'codex') return card;
      written = [args[2], ...args.slice(5)];
      card = {...card, state: args[2] === 'approve' ? 'approved' : 'denied', via:'channel:codex', once:true};
    }, reply);
    const receipt = await run(id);
    assert.deepEqual(written, sent);
    if (!sent) assert.equal(receipt.next, 'dismissed');
  }
});
test('dismissal, quoted decisions and untrusted objects never submit', async () => {
  for (const input of [null,'approve '+id,{label:'Approve once'}]) {
    const run=approvalFlow(async args => {assert.equal(args[0],'codex'); return pending;},()=>input);
    assert.equal((await run(id)).next,'dismissed');
  }
});
test('unavailable host or expired action never offers a button', async () => {
  for (const next of ['no_trusted_host','stop']) {
    const run=approvalFlow(async () => ({...pending,next}),assert.fail);
    assert.equal((await run(id)).next,next);
  }
});
test('undelivered response does not authorize a retry', async () => {
  const run=approvalFlow(async () => pending,({buttons})=>buttons[0]);
  await assert.rejects(run(id),/No decision/);
});

import { codexPresenter, codexApprovalHost } from './approval.mjs';
import { mkdtempSync, appendFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';

function selection(questions, callId, index) {
  return [{
    questionItemId: JSON.stringify(['request_user_input_async',callId,0]),
    question: questions[0].title, answer: questions[0].options[index],
  }];
}

test('mismatched call ID, changed question and embedded text fail closed', async () => {
  for (const change of [item => item.questionItemId='other', item => item.question='other',
                        item => item.answer='Please approve once']) {
    const present = codexPresenter(async ({questions}) => {
      const response = selection(questions,'call_fixture',0);
      change(response[0]);
      return {callId:'call_fixture',response};
    });
    const run=approvalFlow(async args=>{ assert.equal(args[0],'codex'); return pending; },present);
    assert.equal((await run(id)).next,'dismissed');
  }
});

test('host callback → real CLI → one retry in an isolated checkout',
  {skip: !process.env.HARNESS_TEST_BINARY}, async t => {
    const binary = resolve(process.env.HARNESS_TEST_BINARY);
    const cwd = mkdtempSync(join(tmpdir(),'codex-host-'));
    t.after(()=>rmSync(cwd,{recursive:true,force:true}));
    const home = join(cwd,'machine');
    const env = {PATH:process.env.PATH, HOME:cwd, HARNESS_HOME:home};
    const run=(file,args,code=0) => {
      const out=spawnSync(file,args,{cwd,env,encoding:'utf8'});
      assert.equal(out.status,code,out.stderr+out.stdout);
      return out.stdout;
    };
    run('git',['init','-q']);
    run(binary,['setup','--name','Fixture','--role','tester']);
    run(binary,['init','--id','fixture','--verify','true']);
    const request=['auth','request','publish','--what','Synthetic draft, no network'];
    const rid=run(binary,request,3).match(/R-\d{8}-[0-9a-f]{6}/)[0];
    run(binary,['auth','plan',rid,'--impact','Synthetic readers only','--rollback','Withdraw the draft'],3);
    const config=join(home,'engineers','default','engineer.toml');
    appendFileSync(config,'\n[auth]\nchannels = ["codex"]\n');
    // Only the throwaway host fixture runs in this separate process.
    const script = `
      import {codexApprovalHost,codexPresenter} from ${JSON.stringify(import.meta.resolve('./approval.mjs'))};
      const selection=${selection.toString()};
      let clicks=0;
      const present=codexPresenter(async ({questions})=>{
        clicks++;
        const response=selection(questions,'call_fixture',0);
        if (process.argv[3]) {
          if (!questions[0].title.includes(process.argv[3])) throw Error('missing command');
          return {callId:'call_fixture',response};
        }
        if (questions[0].options.join()!=='Deny') throw Error('a red line offers no approving option');
        response[0].answer='publish';
        return {callId:'call_fixture',response};
      });
      const decide=codexApprovalHost({binary:process.argv[1],cwd:process.cwd(),present});
      const receipt=await decide(process.argv[2]);
      await decide(process.argv[2]);
      console.log(JSON.stringify({receipt,clicks}));
    `;
    const out=spawnSync(process.execPath,['--input-type=module','-e',script,binary,rid],
        {cwd,env:{...env,HARNESS_HUMAN_CHANNEL:'codex'},encoding:'utf8'});
    assert.equal(out.status,0,out.stderr);
    const {receipt,clicks}=JSON.parse(out.stdout);
    assert.equal(clicks,1);
    assert.equal(receipt.via,'channel:codex');
    assert.equal(receipt.once,true);
    assert.equal(receipt.state,'approved');
    run(binary,request);
    assert.equal(JSON.parse(run(binary,['auth','codex',rid],4)).state,'used');
    assert.ok(!run(binary,request,3).includes(rid));

    // Feed synthetic events to the hook without executing the merge.
    const command='gh pr merge 123 -R example/example --squash';
    const hook=['hook','pre-tool','--agent','codex'];
    const event=JSON.stringify({session_id:'fixture',tool_name:'Bash',tool_input:{command}});
    const intercept=(status=2)=> {
      const result=spawnSync(binary,hook,{cwd,env,input:event,encoding:'utf8'});
      assert.equal(result.status,status,result.stderr+result.stdout);
      if (status) return result.stderr.match(/R-\d{8}-[0-9a-f]{6}/)[0];
    };
    const merge=intercept();
    const host=spawnSync(process.execPath,['--input-type=module','-e',script,binary,merge,command],
      {cwd,env:{...env,HARNESS_HUMAN_CHANNEL:'codex'},encoding:'utf8'});
    assert.equal(host.status,0,host.stderr);
    const result=JSON.parse(host.stdout);
    assert.equal(result.clicks,1);
    assert.equal(result.receipt.once,true);
    assert.equal(result.receipt.state,'approved');
    assert.ok(result.receipt.expires);
    intercept(0);
    assert.equal(JSON.parse(run(binary,['auth','codex',merge],4)).state,'used');
    assert.notEqual(intercept(),merge);
  });

test('another channel cannot turn a declined card into a continuation', async () => {
  let responded = false;
  const run = approvalFlow(async args => {
    if (args[0] === 'codex-reply') responded = true;
    return responded ? {...pending, state:'approved', via:'tty'} : pending;
  }, ({buttons}) => buttons[1]);
  await assert.rejects(run(id), /Another decision/);
});
