import { test } from 'node:test';
import assert from 'node:assert/strict';
import { approvalFlow, listFlow } from './approval.mjs';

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
import { mkdtempSync, mkdirSync, writeFileSync, appendFileSync, rmSync } from 'node:fs';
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

// --- a numbered list of what waits, bound to the actions it showed (#561) ---

const L = 'L-abcdef12';
const bindingOf = ch => ch.repeat(64);
const optionOf = (number, over = {}) => ({ number, id: `R-20261222-abc12${number}`,
  project: `p${number}@repo${number}`, summary: `repo — owner-decision: item ${number}`,
  binding: bindingOf(String(number)), state: 'pending', next: 'host_choice',
  unavailable: null, entries: [{ via: 'host', available: true, reason: '' }], ...over });
const listOf = options => ({ version: 1, list: L, binding: bindingOf('f'), created: '2026-12-22T10:00:00Z',
  options, unhandled: options.filter(o => o.state === 'pending').map(o => ({ number: o.number, id: o.id })) });

test('one approve and one deny in one list: each written once with its own binding, never replayed', async () => {
  const one = optionOf(1), two = optionOf(2);
  const writes = [];
  let options = [one, two];
  const run = listFlow(async args => {
    if (args[0] === 'codex-list') return listOf(options);
    writes.push(args);
    const [n, choice] = args[3].split('=');
    options = options.map(o => o.number === Number(n)
      ? { ...o, state: choice === 'approve' ? 'approved' : 'denied', via: 'channel:codex', once: true } : o);
    return listOf(options);
  }, ({ text, options: offered }) => {
    assert.equal(offered.length, 2, 'only pending options the host may present are offered');
    assert.ok(text.includes('1. "repo — owner-decision: item 1"') && text.includes('2. "repo — owner-decision: item 2"'));
    return [
      { number: 1, choice: offered[0].approve },
      { number: 2, choice: offered[1].deny },
      // A number offered once is never submitted twice, and an unknown number is ignored.
      { number: 1, choice: offered[0].approve },
      { number: 9, choice: offered[0].approve },
    ];
  });
  const receipt = await run();
  assert.deepEqual(writes, [
    ['codex-reply-list', L, '--answer', '1=approve', '--binding', one.binding],
    ['codex-reply-list', L, '--answer', '2=deny', '--binding', two.binding],
  ]);
  assert.deepEqual(receipt.options.map(o => o.state), ['approved', 'denied']);
  assert.deepEqual(receipt.unhandled, []);
  assert.deepEqual(receipt.refused, []);
});

test('replying to one option leaves the other pending, and an option nobody may present is not offered', async () => {
  const one = optionOf(1), two = optionOf(2);
  const writes = [];
  let options = [one, two];
  const run = listFlow(async args => {
    if (args[0] === 'codex-list') return listOf(options);
    writes.push(args);
    options = options.map(o => o.number === 2 ? { ...o, state: 'approved', via: 'channel:codex', once: true } : o);
    return listOf(options);
  }, ({ options: offered }) => {
    assert.deepEqual(offered.map(o => o.number), [1, 2]);
    return [{ number: 2, choice: offered[1].approve }];
  });
  const receipt = await run();
  assert.deepEqual(writes.map(w => w[3]), ['2=approve']);
  assert.deepEqual(receipt.unhandled, [{ number: 1, id: one.id }], 'only the unanswered option is offered again');

  // An option the host may not present (no trusted host, unsupported origin, a red line) is not
  // offered at all; the text names the reason and the other ways to confirm it.
  const refusedOption = optionOf(1, { unavailable: 'channel_not_registered',
    entries: [{ via: 'host', available: false, reason: 'channel_not_registered' },
      { via: 'chat', available: false, reason: 'a chat answers only the requests of the repository it is typed in' },
      { via: 'terminal', available: true, reason: '', approve: 'harness auth approve R-1', deny: 'harness auth deny R-1' }] });
  const redOption = optionOf(2, { level: 'red', target: 'main',
    entries: [{ via: 'host', available: false, reason: 'a red line is approved in its own card' }] });
  let shown = null;
  const idle = listFlow(async () => listOf([refusedOption, redOption]), args => { shown = args; return []; });
  const idleReceipt = await idle();
  assert.equal(shown, null, 'nothing offerable opens no form');
  assert.equal(idleReceipt.options.length, 2);
  // The rendered text of a list that has offerable options explains why one of them has no button.
  const mixed = listFlow(async () => listOf([one, refusedOption, redOption]), async ({ text, options: offered }) => {
    assert.deepEqual(offered.map(o => o.number), [1]);
    assert.ok(text.includes('No button here: channel_not_registered'));
    assert.ok(text.includes('terminal: harness auth approve R-1'));
    assert.ok(text.includes('No button here: a red line is approved in its own card'));
    return null;
  });
  assert.equal((await mixed()).next, 'dismissed');
});

test('a presenter that cannot name the option, or a stale list, approves nothing', async () => {
  const one = optionOf(1);
  let writes = 0;
  const untrusted = listFlow(async args => {
    if (args[0] === 'codex-list') return listOf([one]);
    writes++;
    return listOf([one]);
  }, () => [{ number: 1, choice: Object.freeze({ label: 'Approve 1 once' }) }, 'approve', 1]);
  const receipt = await untrusted();
  assert.equal(writes, 0, 'a copied object or a string is not a choice');
  assert.equal(receipt.options[0].state, 'pending');

  let reads = 0;
  const stale = listFlow(async args => {
    if (args[0] === 'codex-list') {
      reads++;
      return reads === 1 ? listOf([one]) : { ...listOf([one]), binding: bindingOf('e') };
    }
    return listOf([one]);
  }, ({ options }) => [{ number: 1, choice: options[0].approve }]);
  await assert.rejects(stale(), /List changed/);
});

test('a partial failure names only the unhandled option and never replays the one already decided', async () => {
  const one = optionOf(1), two = optionOf(2);
  const writes = [];
  let options = [one, two];
  const run = listFlow(async args => {
    if (args[0] === 'codex-list') return listOf(options);
    writes.push(args);
    const n = args[3].split('=')[0];
    if (n === '2') throw Error('stale action binding');
    options = options.map(o => o.number === 1 ? { ...o, state: 'approved', via: 'channel:codex', once: true } : o);
    return listOf(options);
  }, ({ options: offered }) => [
    { number: 1, choice: offered[0].approve },
    { number: 2, choice: offered[1].approve },
  ]);
  const receipt = await run();
  assert.deepEqual(writes.map(w => w[3]), ['1=approve', '2=approve']);
  assert.deepEqual(receipt.unhandled, [{ number: 2, id: two.id }], 'the failure leaves only the unhandled option');
  assert.equal(receipt.refused.length, 1);
  assert.equal(receipt.refused[0].number, 2);
  assert.match(receipt.refused[0].reason, /stale action binding/);
  assert.deepEqual(receipt.options.map(o => o.state), ['approved', 'pending']);
});

test('dismissing a list, or a reply without a binding, submits nothing', async () => {
  const one = optionOf(1);
  let writes = 0;
  const dismissed = listFlow(async args => { if (args[0] !== 'codex-list') writes++; return listOf([one]); }, () => null);
  assert.equal((await dismissed()).next, 'dismissed');
  const bad = listFlow(async args => { if (args[0] !== 'codex-list') writes++; return listOf([one]); }, () => 'approve 1');
  await assert.rejects(bad(), /no selection|No decision|not an array/);
  assert.equal(writes, 0);
});

// The repro of #561: one message listing two pending requests of two repositories, a contract
// change and a pull-request merge. A trusted Codex host shows them as one numbered list; the
// human approves one and denies the other; each is read back for itself; an agent cannot sign.
test('two repositories in one numbered list: approve, deny, per-item readback, no agent signature',
  {skip: !process.env.HARNESS_TEST_BINARY}, async t => {
    const binary = resolve(process.env.HARNESS_TEST_BINARY);
    const dir = mkdtempSync(join(tmpdir(), 'codex-list-'));
    t.after(() => { try { rmSync(dir, {recursive: true, force: true, maxRetries: 10, retryDelay: 100}); } catch {} });
    const alpha = join(dir, 'alpha');
    const beta = join(dir, 'beta');
    const env = {PATH: process.env.PATH, HOME: dir, HARNESS_HOME: join(dir, 'machine')};
    const run = (file, args, code = 0, cwd = alpha) => {
      const out = spawnSync(file, args, {cwd, env, encoding: 'utf8'});
      assert.equal(out.status, code, `${file} ${args.join(' ')} in ${cwd}\n${out.stderr}${out.stdout}`);
      return out.stdout;
    };
    for (const [repo, id] of [[alpha, 'alpha'], [beta, 'beta']]) {
      mkdirSync(repo);
      run('git', ['init', '-q'], 0, repo);
      if (id === 'alpha') run(binary, ['setup', '--name', 'Fixture', '--role', 'tester'], 0, repo);
      run(binary, ['init', '--id', id, '--verify', 'true'], 0, repo);
      writeFileSync(join(repo, 'app.txt'), 'hello\n');
      run('git', ['add', '-A'], 0, repo);
      run('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.invalid', 'commit', '-q', '-m', 'adopt'], 0, repo);
    }
    appendFileSync(join(env.HARNESS_HOME, 'engineers/default/engineer.toml'), '\n[auth]\nchannels = ["codex"]\n');
    // Item 1: a contract change in alpha, by weakening the accepted verification rules.
    run(binary, ['task', 'new', 'list fixture', '--due', '1d', '--dod', 'fixture'], 0, alpha);
    appendFileSync(join(alpha, '.harness/project.toml'),
      '\n[[gates.part]]\nid = "docs"\nrun = "make docs-check"\nreads = ["**"]\n');
    const contractOut = run(binary, ['dod', 'check', '--no-run'], 2, alpha);
    const contractId = contractOut.match(/R-\d{8}-[0-9a-f]{6}/)[0];
    // Item 2: a pull-request merge intercepted in beta's session: a tripwire origin with the exact command.
    const merge = 'gh pr merge 7 --squash -R acme/shop';
    const event = JSON.stringify({session_id: 'fixture', cwd: beta, tool_name: 'Bash',
      tool_input: {command: merge}, tool_use_id: 't-merge'});
    const intercept = spawnSync(binary, ['hook', 'pre-tool', '--agent', 'codex'],
      {cwd: beta, env, input: event, encoding: 'utf8'});
    assert.equal(intercept.status, 2, intercept.stderr);
    const mergeId = intercept.stderr.match(/R-\d{8}-[0-9a-f]{6}/)[0];

    const script = `
      import {codexApprovalHost} from ${JSON.stringify(import.meta.resolve('./approval.mjs'))};
      const host = codexApprovalHost({
        binary: process.argv[1], cwd: process.argv[2],
        present: () => { throw Error('single card must not be used for a list'); },
        presentList: async ({text, options}) => {
          const done = [];
          for (const option of options) {
            if (option.id === process.argv[3]) done.push({number: option.number, choice: option.approve});
            if (option.id === process.argv[4]) done.push({number: option.number, choice: option.deny});
          }
          console.log(JSON.stringify({text, offered: options.map(o => ({number: o.number, id: o.id, binding: o.binding, entries: o.entries}))}));
          return done;
        },
      });
      const receipt = await host.list();
      console.log(JSON.stringify({receipt}));
    `;
    const hostOut = spawnSync(process.execPath,
      ['--input-type=module', '-e', script, binary, alpha, contractId, mergeId],
      {cwd: alpha, env: {...env, HARNESS_HUMAN_CHANNEL: 'codex'}, encoding: 'utf8'});
    assert.equal(hostOut.status, 0, hostOut.stderr + hostOut.stdout);
    const lines = hostOut.stdout.trim().split('\n').map(line => JSON.parse(line));
    const shown = lines.find(line => line.text !== undefined);
    const receipt = lines.find(line => line.receipt !== undefined).receipt;
    assert.equal(shown.offered.length, 2, 'both repositories are offered, each bound');
    const presented = shown.offered.find(o => o.id === contractId);
    const presentedMerge = shown.offered.find(o => o.id === mergeId);
    assert.match(presented.binding, /^[a-f0-9]{64}$/);
    assert.match(presentedMerge.binding, /^[a-f0-9]{64}$/);
    assert.ok(shown.text.includes('alpha') && shown.text.includes('beta'), shown.text);
    assert.ok(shown.text.includes(merge), 'the exact command is shown');
    // Read back per item: one approved (one use), the other denied.
    assert.equal(run(binary, ['auth', 'show', contractId, '--json'], 0).length > 0, true);
    assert.equal(JSON.parse(run(binary, ['auth', 'codex', contractId], 0, alpha)).state, 'approved');
    assert.equal(JSON.parse(run(binary, ['auth', 'codex', contractId], 0, alpha)).once, true);
    assert.equal(JSON.parse(run(binary, ['auth', 'codex', mergeId], 4, beta)).state, 'denied');
    assert.deepEqual(receipt.options.map(o => o.state), ['approved', 'denied']);
    assert.deepEqual(receipt.unhandled, []);
    // The approved contract is in force again when the check is retried; the approval is then used.
    assert.doesNotMatch(run(binary, ['dod', 'check', '--no-run'], 2, alpha), /FAIL +contract/);
    assert.equal(JSON.parse(run(binary, ['auth', 'codex', contractId], 4, alpha)).state, 'used');
    // Read back the same list by its id: the used option shows its approval spent and the
    // original action's result not yet seen; a fresh list of what waits no longer includes either.
    const listId = receipt.list;
    const after = JSON.parse(run(binary, ['auth', 'codex-list', listId], 0, alpha));
    const spent = after.options.find(o => o.id === contractId);
    assert.equal(spent.state, 'used');
    assert.equal(spent.next, 'no_replay');
    assert.deepEqual(spent.action_result, {ok: null, at: null});
    assert.equal(after.options.find(o => o.id === mergeId).state, 'denied');
    assert.deepEqual(after.unhandled, []);
    const fresh = JSON.parse(run(binary, ['auth', 'codex-list'], 4, alpha));
    assert.deepEqual(fresh.options, [], 'nothing waits any more');
    // An agent cannot sign for the human: the same command with the agent markers is refused.
    const option = after.options.find(o => o.id === mergeId);
    const signed = spawnSync(binary, ['auth', 'codex-reply-list', listId, '--answer',
      `${option.number}=approve`, '--binding', option.binding],
      {cwd: beta, env: {...env, HARNESS_HUMAN_CHANNEL: 'codex', HARNESS_DELEGATED: '1'}, encoding: 'utf8'});
    assert.equal(signed.status, 4, signed.stderr + signed.stdout);
    assert.match(signed.stderr, /agent session cannot make it/);
    assert.equal(JSON.parse(run(binary, ['auth', 'codex', mergeId], 4, beta)).state, 'denied');
    // The repro's plain numbered reply, with no list, approves nothing and says why.
    const plain = spawnSync(binary, ['hook', 'prompt', '--agent', 'codex'],
      {cwd: alpha, env, input: JSON.stringify({session_id: 'fixture', cwd: alpha,
        prompt: '1. 允许\n2. 允许'}), encoding: 'utf8'});
    assert.match(plain.stdout, /numbered reply names no list/);
  });
