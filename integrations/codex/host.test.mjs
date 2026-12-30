import test from 'node:test';
import assert from 'node:assert/strict';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StdioClientTransport} from '@modelcontextprotocol/sdk/client/stdio.js';
import {ElicitRequestSchema} from '@modelcontextprotocol/sdk/types.js';
import {mkdtempSync, mkdirSync, appendFileSync, rmSync, readFileSync, writeFileSync} from 'node:fs';
import {resolve,join} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {realpathSync} from 'node:fs';

// The checkout digest harness uses: sha256 of the real git dir, first 8 hex digits.
function checkoutOf(root){
  const gitDir=spawnSync('git',['-C',root,'rev-parse','--absolute-git-dir'],{encoding:'utf8'});
  assert.equal(gitDir.status,0,gitDir.stderr);
  return createHash('sha256').update(realpathSync(gitDir.stdout.trim())).digest('hex').slice(0,8);
}

test('real MCP stdio and CLI, simulated UI, temporary account only',async t=>{
  const binary=resolve(process.env.HARNESS_TEST_BINARY);
  const cwd=mkdtempSync(join(tmpdir(),'harness-mcp-'));
  t.after(()=>rmSync(cwd,{recursive:true,force:true}));
  const env={HOME:cwd,PATH:process.env.PATH,HARNESS_HOME:join(cwd,'fixture')};
  function run(file,args,status=0){
    const result=spawnSync(file,args,{cwd,env,encoding:'utf8'});
    assert.equal(result.status,status,result.stderr+result.stdout);
    return result.stdout;
  }
  run('git',['init','-q']);
  run(binary,['setup','--name','Fixture','--role','tester']);
  run(binary,['init','--id','fixture','--verify','true']);
  const request=['auth','request','publish','--what','Synthetic publication only'];
  const id=run(binary,request,3).match(/R-\d{8}-[a-f0-9]{6}/)[0];
  run(binary,['auth','plan',id,'--impact','Synthetic readers only','--rollback','Withdraw the draft'],3);
  appendFileSync(join(env.HARNESS_HOME,'engineers/default/engineer.toml'),'\n[auth]\nchannels = ["codex"]\n');
  const client=new Client({name:'fixture',version:'1'},{capabilities:{elicitation:{form:{}}}});
  let clicks=0;
  client.setRequestHandler(ElicitRequestSchema, async ({params})=>{
    assert.ok(params.message.includes(id) && params.message.includes(request[4]));
    assert.ok(params.message.includes('Synthetic readers only'));
    assert.deepEqual(params.requestedSchema.required,['target']);
    clicks++;
    if (clicks===1) return {action:'cancel'};
    return {action:'accept',content:{target:clicks===2 ? 'something else' : 'publish'}};
  });
  await client.connect(new StdioClientTransport({command:process.execPath,
    args:[fileURLToPath(new URL('./host.mjs',import.meta.url)),binary,cwd],
    cwd,env:{...env,HARNESS_HUMAN_CHANNEL:'codex'}}));
  try {
    const call=args=>client.callTool({name:'present_request',arguments:args});
    assert.equal((await call({id,answer:'approve'})).isError,true);
    assert.equal(clicks,0);
    async function read(){
      const result=await call({id});
      assert.ok(!result.isError,result.content[0].text);
      return JSON.parse(result.content[0].text);
    }
    assert.equal((await read()).next,'dismissed');
    assert.equal((await call({id})).isError,true,'the wrong target approves nothing');
    assert.equal((await read()).state,'approved');
    assert.equal((await read()).once,true);
    assert.ok(Number.isFinite(Date.parse((await read()).expires)));
    run(binary,request);
    assert.equal((await read()).state,'used');
    assert.equal(clicks,3);
  } finally {await client.close()}
});

test('pinned main checkout presents and replies to a request filed in a linked worktree, refuses another repo',async t=>{
  const binary=resolve(process.env.HARNESS_TEST_BINARY);
  const dir=mkdtempSync(join(tmpdir(),'harness-mcp-worktree-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const main=join(dir,'repo');
  const sibling=join(dir,'sibling');
  const other=join(dir,'other');
  const env={HOME:dir,PATH:process.env.PATH,HARNESS_HOME:join(dir,'fixture')};
  function run(file,args,status=0,cwd=main){
    const result=spawnSync(file,args,{cwd,env,encoding:'utf8'});
    assert.equal(result.status,status,`${file} ${args.join(' ')} in ${cwd}\n${result.stderr}${result.stdout}`);
    return result.stdout;
  }
  mkdirSync(main);
  run('git',['init','-q']);
  run(binary,['setup','--name','Fixture','--role','tester']);
  run(binary,['init','--id','fixture','--verify','true']);
  run('git',['add','-A']);
  run('git',['-c','user.name=t','-c','user.email=t@example.invalid','commit','-q','-m','adopt']);
  run('git',['worktree','add','-q',sibling,'-b','sibling']);
  // The request is filed by the task running in the sibling worktree.
  const request=['auth','request','publish','--what','Draft PR from the sibling worktree'];
  const filed=run(binary,request,3,sibling);
  const id=filed.match(/R-\d{8}-[a-f0-9]{6}/)[0];
  run(binary,['auth','plan',id,'--impact','Synthetic readers only','--rollback','Withdraw the draft'],3,sibling);
  appendFileSync(join(env.HARNESS_HOME,'engineers/default/engineer.toml'),'\n[auth]\nchannels = ["codex"]\n');
  // The card shown to the human names the requesting (sibling) checkout, not the pinned root.
  const siblingCard=JSON.parse(run(binary,['-C',sibling,'auth','codex',id],3));
  assert.equal(siblingCard.action.checkout,checkoutOf(sibling));
  assert.notEqual(checkoutOf(sibling),checkoutOf(main));
  const client=new Client({name:'fixture',version:'1'},{capabilities:{elicitation:{form:{}}}});
  let clicks=0, shown=null;
  client.setRequestHandler(ElicitRequestSchema, async ({params})=>{
    shown=params.message;
    clicks++;
    return {action:'accept',content:{target:'publish'}};
  });
  // The MCP host is pinned to the main checkout, not the worktree that filed the request.
  await client.connect(new StdioClientTransport({command:process.execPath,
    args:[fileURLToPath(new URL('./host.mjs',import.meta.url)),binary,main],
    cwd:main,env:{...env,HARNESS_HUMAN_CHANNEL:'codex'}}));
  try {
    const call=args=>client.callTool({name:'present_request',arguments:args});
    const card=await call({id});
    assert.ok(!card.isError,card.content[0].text);
    const receipt=JSON.parse(card.content[0].text);
    assert.equal(clicks,1);
    assert.equal(receipt.state,'approved');
    assert.equal(receipt.via,'channel:codex');
    assert.equal(receipt.once,true);
    // The card shown to the human was the same bound action the sibling reads.
    const shownCard=JSON.parse(shown.split('\n').slice(1).join('\n'));
    assert.equal(shownCard.checkout,siblingCard.action.checkout);
    assert.equal(shownCard.project,siblingCard.action.project);
    assert.equal(receipt.binding,siblingCard.binding);
    // The retried request in the requesting worktree consumes the one-time approval.
    run(binary,request,0,sibling);
    const spent=JSON.parse(run(binary,['auth','codex',id],4));
    assert.equal(spent.state,'used');
    assert.equal(spent.action.checkout,siblingCard.action.checkout);
    // A second retry in the worktree files a fresh pending request, never an auto-approval.
    const again=run(binary,request,3,sibling);
    assert.ok(again.includes('has not been asked yet'));
    assert.ok(!again.includes(id));

    // A request filed in another repository is refused by the pinned host.
    mkdirSync(other);
    run('git',['init','-q'],0,other);
    run(binary,['init','--id','other','--verify','true'],0,other);
    const foreign=run(binary,request,3,other);
    const foreignId=foreign.match(/R-\d{8}-[a-f0-9]{6}/)[0];
    const foreignCard=JSON.parse(run(binary,['-C',other,'auth','codex',foreignId],3));
    assert.notEqual(foreignCard.action.project,siblingCard.action.project);
    const refused=await call({id:foreignId});
    assert.equal(refused.isError,true);
    assert.ok(refused.content[0].text.includes('another project'),refused.content[0].text);
    assert.equal(clicks,1);
  } finally {await client.close()}
});

test('an accept that carries no choice is not a decision: a client may send one by itself',async t=>{
  const binary=resolve(process.env.HARNESS_TEST_BINARY);
  const cwd=mkdtempSync(join(tmpdir(),'harness-mcp-choice-'));
  t.after(()=>rmSync(cwd,{recursive:true,force:true}));
  const env={HOME:cwd,PATH:process.env.PATH,HARNESS_HOME:join(cwd,'fixture')};
  function run(file,args,status=0){
    const result=spawnSync(file,args,{cwd,env,encoding:'utf8'});
    assert.equal(result.status,status,result.stderr+result.stdout);
    return result.stdout;
  }
  run('git',['init','-q']);
  run(binary,['setup','--name','Fixture','--role','tester']);
  run(binary,['init','--id','fixture','--verify','true']);
  const request=['auth','request','owner-decision','--what','Synthetic decision only'];
  const id=run(binary,request,3).match(/R-\d{8}-[a-f0-9]{6}/)[0];
  appendFileSync(join(env.HARNESS_HOME,'engineers/default/engineer.toml'),'\n[auth]\nchannels = ["codex"]\n');
  const client=new Client({name:'fixture',version:'1'},{capabilities:{elicitation:{form:{}}}});
  let answer;
  client.setRequestHandler(ElicitRequestSchema, async ({params})=>answer(params.requestedSchema));
  await client.connect(new StdioClientTransport({command:process.execPath,
    args:[fileURLToPath(new URL('./host.mjs',import.meta.url)),binary,cwd],
    cwd,env:{...env,HARNESS_HUMAN_CHANNEL:'codex'}}));
  try {
    const present=()=>client.callTool({name:'present_request',arguments:{id}});
    const state=code=>JSON.parse(run(binary,['auth','codex',id],code)).state;
    // Codex with approvals off accepts, unseen, every form that has no field.
    answer=({properties})=>{
      assert.notEqual(Object.keys(properties).length,0,'a form with no field can be accepted unseen');
      return {action:'accept',content:{}};
    };
    await present();
    assert.equal(state(3),'pending');
    answer=()=>({action:'accept'});
    await present();
    assert.equal(state(3),'pending');
    answer=({required,properties})=>{
      assert.deepEqual(required,['decision']);
      assert.equal(properties.decision.default,undefined,'nothing is chosen beforehand');
      return {action:'accept',content:{decision:properties.decision.enum[0]}};
    };
    const receipt=JSON.parse((await present()).content[0].text);
    assert.equal(receipt.state,'approved');
    assert.equal(receipt.once,true);
  } finally {await client.close()}
});

function contractFixture(t) {
  const binary = resolve(process.env.HARNESS_TEST_BINARY);
  const cwd = mkdtempSync(join(tmpdir(), 'harness-contract-'));
  t.after(() => rmSync(cwd, {recursive:true, force:true}));
  const env = {HOME:cwd, PATH:process.env.PATH, HARNESS_HOME:join(cwd, 'fixture')};
  function run(args, status = 0, input) {
    const out = spawnSync(binary, args, {cwd, env, input, encoding:'utf8'});
    assert.equal(out.status, status, out.stderr + out.stdout);
    return out.stdout;
  }
  assert.equal(spawnSync('git', ['init', '-q'], {cwd, env}).status, 0);
  run(['setup', '--name', 'Fixture', '--role', 'tester']);
  run(['init', '--id', 'fixture', '--verify', 'true']);
  run(['task', 'new', 'test', '--due', '1d', '--dod', 'fixture']);
  const check = () => run(['dod', 'check', '--no-run'], 2);
  assert.doesNotMatch(check(), /FAIL +contract/);
  appendFileSync(join(cwd, '.harness/project.toml'),
    '\n[[gates.part]]\nid = "docs"\nrun = "make docs-check"\nreads = ["**"]\n');
  const id = check().match(/R-\d{8}-[a-f0-9]{6}/)[0];
  const read = status => JSON.parse(run(['auth', 'codex', id], status));
  return {binary, cwd, env, id, check, read, run};
}

for (const decision of ['accept', 'decline']) {
  test('contract form → CLI receipt after cancel and ' + decision, async t => {
    const {binary, cwd, env, id, check, read} = contractFixture(t);
    appendFileSync(join(env.HARNESS_HOME, 'engineers/default/engineer.toml'), '\n[auth]\nchannels = ["codex"]\n');
    const client = new Client({name:'fixture',version:'1'}, {capabilities:{elicitation:{form:{}}}});
    let clicks = 0;
    client.setRequestHandler(ElicitRequestSchema, async ({params}) => {
      assert.ok(params.message.includes(id) && params.message.includes(checkoutOf(cwd)));
      assert.match(params.message, /make docs-check/);
      assert.doesNotMatch(params.message, /"origin":/);
      assert.deepEqual(params.requestedSchema.required, ['decision']);
      if (++clicks === 1) return {action:'cancel'};
      return decision === 'decline' ? {action:'decline'} :
        {action:'accept',content:{decision:params.requestedSchema.properties.decision.enum[0]}};
    });
    await client.connect(new StdioClientTransport({command:process.execPath,
      args:[fileURLToPath(new URL('./host.mjs',import.meta.url)), binary, cwd],
      cwd, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}}));
    try {
      const present = async () => {
        const result = await client.callTool({name:'present_request', arguments:{id}});
        assert.ok(!result.isError, result.content[0].text);
        return JSON.parse(result.content[0].text);
      };
      assert.equal((await present()).next, 'dismissed');
      assert.equal(read(3).state, 'pending');
      const receipt = await present();
      assert.equal(receipt.via, 'channel:codex');
      if (decision === 'accept') {
        assert.equal(receipt.state, 'approved');
        assert.equal(receipt.once, true);
        assert.doesNotMatch(check(), /FAIL +contract/);
        assert.equal(read(4).state, 'used');
      } else {
        assert.equal(receipt.state, 'denied');
        assert.match(check(), /FAIL +contract/);
        assert.equal(read(4).state, 'denied');
      }
      assert.equal(clicks, 2);
    } finally { await client.close(); }
  });
}

for (const agent of ['codex', 'claude']) {
  test(agent + ' chat → one contract decision without a registered relay', t => {
    const {cwd, id, check, read, run} = contractFixture(t);
    const card = read(3);
    assert.equal(card.unavailable, 'channel_not_registered');
    assert.deepEqual(card.choices, []);
    const prompt = text => run(['hook', 'prompt', '--agent', agent], 0,
      JSON.stringify({session_id:'fixture', cwd, prompt:text}));
    prompt('Example: ' + card.chat.approve);
    prompt('<send_user_message_question_reply>' + card.chat.approve + '</send_user_message_question_reply>');
    assert.equal(read(3).state, 'pending');
    const file = join(cwd, '.harness/project.toml');
    const original = readFileSync(file, 'utf8');
    writeFileSync(file, original.replace('make docs-check', 'different gate'));
    assert.match(prompt(card.chat.approve), /Cannot confirm the current contract/);
    writeFileSync(file, original);
    assert.equal(read(3).state, 'pending');
    prompt(card.chat.approve);
    const receipt = read(0);
    assert.equal(receipt.action.id, id);
    assert.equal(receipt.via, 'chat');
    assert.equal(receipt.once, true);
    assert.doesNotMatch(check(), /FAIL +contract/);
    prompt(card.chat.approve);
    assert.equal(read(4).state, 'used');
  });
}

test('a moved or disabled Codex prompt hook cannot be advertised as a chat fallback', t => {
  const {cwd, env, check, read} = contractFixture(t);
  const home = join(cwd, 'codex');
  mkdirSync(home);
  env.CODEX_HOME = home;
  env.CODEX_THREAD_ID = 'fixture';
  const hooks = join(home, 'hooks.json');
  const group = command => ({hooks:[{type:'command', command}]});
  writeFileSync(hooks, JSON.stringify({hooks:{UserPromptSubmit:[
    group('other'), group('harness hook prompt --agent codex')
  ]}}));
  const trust = (slot, enabled) => writeFileSync(join(home, 'config.toml'),
    '[hooks.state.' + JSON.stringify(hooks + ':user_prompt_submit:' + slot + ':0') + ']\n' +
    'trusted_hash = "sha256:fixture"\nenabled = ' + enabled + '\n');
  const merge = () => spawnSync(resolve(process.env.HARNESS_TEST_BINARY),
    ['hook', 'pre-tool', '--agent', 'codex'], {cwd, env, encoding:'utf8',
      input:JSON.stringify({session_id:'test', tool_name:'Bash',
        tool_input:{command:'gh pr merge 123 -R example/example --squash'}})});
  for (const [slot, enabled] of [[2,true],[1,false]]) {
    trust(slot, enabled);
    const card = read(3);
    assert.equal(card.chat, undefined);
    assert.match(card.guidance, /UserPromptSubmit/);
    const blocked = merge();
    assert.equal(blocked.status, 2);
    assert.match(blocked.stderr, /UserPromptSubmit/);
    assert.doesNotMatch(blocked.stderr, /approve R-/);
    assert.match(check(), /\/hooks/);
    delete env.CODEX_THREAD_ID;
    assert.match(check(), /approve R-.* once/);
    env.CODEX_THREAD_ID = 'fixture';
  }
  trust(1,true);
  assert.match(merge().stderr, /without backticks: approve R-/);
  assert.match(read(3).chat.approve, /^approve R-.* once$/);
  assert.match(check(), /approve R-.* once/);
});

// A two-repository list: item 1 is a contract weakening (owner-decision, contract origin) in one
// repository; item 2 is a tripwire-intercepted PR merge (shared-change, tripwire origin) in
// another. A trusted client binds each number to its original message, repository, request id,
// action summary and binding; the human picks one-time decisions per item; every picked item is
// recorded against that item and read back. Covers one allowed and one refused, and replying to
// only one item. The simulator stands in for the trusted UI; nothing here is a real approval.
function listFixture(t) {
  const binary = resolve(process.env.HARNESS_TEST_BINARY);
  const dir = mkdtempSync(join(tmpdir(), 'harness-mcp-list-'));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const a = join(dir, 'repo-a'), b = join(dir, 'repo-b');
  const env = {HOME:dir, PATH:process.env.PATH, HARNESS_HOME:join(dir, 'fixture')};
  const run = (cwd, args, status = 0, input) => {
    const out = spawnSync(binary, args, {cwd, env, input, encoding:'utf8'});
    assert.equal(out.status, status, `${cwd} harness ${args.join(' ')}\n${out.stdout}${out.stderr}`);
    return out.stdout;
  };
  for (const [repo, id] of [[a, 'shop-a'], [b, 'shop-b']]) {
    mkdirSync(repo);
    assert.equal(spawnSync('git', ['init', '-q'], {cwd:repo, env}).status, 0);
    run(repo, ['setup', '--name', 'Fixture', '--role', 'tester']);
    run(repo, ['init', '--id', id, '--verify', 'true']);
  }
  appendFileSync(join(env.HARNESS_HOME, 'engineers/default/engineer.toml'), '\n[auth]\nchannels = ["codex"]\n');
  // Item 1: repository A weakens its contract (adds a gate part), which asks owner-decision.
  run(a, ['task', 'new', 'contract change', '--due', '1d', '--dod', 'x']);
  appendFileSync(join(a, '.harness/project.toml'),
    '\n[[gates.part]]\nid = "docs"\nrun = "make docs-check"\nreads = ["**"]\n');
  run(a, ['dod', 'check', '--no-run'], 2);
  // Item 2: repository B intercepts a PR merge with the shared-change tripwire.
  const merge = ['hook', 'pre-tool', '--agent', 'codex'];
  const mergeEvent = JSON.stringify({session_id:'s1', tool_name:'Bash',
    tool_input:{command:'gh pr merge 7 -R acme/b --squash'}, tool_use_id:'u1'});
  const blocked = spawnSync(binary, merge, {cwd:b, env, input:mergeEvent, encoding:'utf8'});
  assert.equal(blocked.status, 2, blocked.stderr + blocked.stdout);
  const host = {...env, HARNESS_HUMAN_CHANNEL:'codex'};
  const hostRun = (cwd, args, status = 0) => {
    const out = spawnSync(binary, args, {cwd, env:host, encoding:'utf8'});
    assert.equal(out.status, status, `${cwd} harness ${args.join(' ')}\n${out.stdout}${out.stderr}`);
    return out.stdout;
  };
  const list = JSON.parse(hostRun(a, ['auth', 'codex-list'], 3));
  return {binary, dir, a, b, env, host, run, hostRun, list, mergeEvent};
}

test('numbered list: two repositories, one allowed, one refused, each bound and read back', async t => {
  const {binary, dir, a, b, env, run, hostRun, host, list, mergeEvent} = listFixture(t);
  assert.equal(list.version, 1);
  assert.equal(list.count, 2);
  assert.equal(list.items.length, 2);
  const [one, two] = list.items;
  assert.deepEqual([one.number, two.number], [1, 2]);
  assert.equal(one.project_name, 'shop-a');
  assert.equal(two.project_name, 'shop-b');
  // Each item names its original message (the request id), repository, action summary and binding.
  assert.match(one.request, /^R-\d{8}-[0-9a-f]{6}$/);
  assert.match(two.request, /^R-\d{8}-[0-9a-f]{6}$/);
  assert.ok(one.repository.endsWith('repo-a'), one.repository);
  assert.ok(two.repository.endsWith('repo-b'), two.repository);
  assert.ok(one.what.includes('project contract'), one.what);
  assert.equal(two.what, 'gh pr merge 7 -R acme/b --squash');
  assert.equal(one.binding, JSON.parse(hostRun(a, ['auth', 'codex', one.request], 3)).binding);
  assert.equal(two.binding, JSON.parse(hostRun(b, ['auth', 'codex', two.request], 3)).binding);
  // The one-time entries and their reasons are on each item from the first ask.
  for (const item of [one, two]) {
    assert.equal(item.confirmable, true, JSON.stringify(item));
    const form = item.confirmations.find(entry => entry.via === 'form');
    assert.equal(form.available, true);
    assert.ok(form.command.includes('present_request'));
    assert.ok(item.confirmation.includes('registered approval form: available'));
  }
  // Showing the same list again is the same message: same id and binding.
  assert.deepEqual(JSON.parse(hostRun(a, ['auth', 'codex-list'], 3)), list);

  // A typed numbered reply in chat is never an authorization, and says which entries carry one.
  const reply = run(a, ['hook', 'prompt', '--agent', 'codex'], 0,
    JSON.stringify({session_id:'s1', cwd:a, prompt:'1. 允许\n2. 允许'}));
  assert.match(reply, /numbered reply has no trusted binding/i);
  assert.match(reply, /Nothing changed/);
  assert.equal(JSON.parse(hostRun(a, ['auth', 'codex', one.request], 3)).state, 'pending');
  assert.equal(JSON.parse(hostRun(b, ['auth', 'codex', two.request], 3)).state, 'pending');

  // The host picks one-time decisions: item 1 allowed, item 2 refused; every choice is shown.
  const client = new Client({name:'fixture', version:'1'}, {capabilities:{elicitation:{form:{}}}});
  let shown = null, picks = 0;
  client.setRequestHandler(ElicitRequestSchema, async ({params}) => {
    picks++;
    shown = params;
    if (picks > 1) {
      // The duplicate delivery shows the remaining pending items; cancel decides nothing.
      assert.equal(params.requestedSchema.required.length, 1);
      return {action:'cancel'};
    }
    assert.equal(params.requestedSchema.required.length, 2);
    assert.match(params.message, new RegExp(one.request));
    assert.match(params.message, new RegExp(two.request));
    assert.match(params.message, /repo-a/);
    assert.match(params.message, /repo-b/);
    assert.match(params.message, /shop-a/);
    assert.match(params.message, /shop-b/);
    assert.match(params.message, new RegExp(`List ${list.list}`));
    return {action:'accept', content:{'1':'Approve once', '2':'Deny'}};
  });
  await client.connect(new StdioClientTransport({command:process.execPath,
    args:[fileURLToPath(new URL('./host.mjs', import.meta.url)), binary, a],
    cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}}));
  try {
    const result = await client.callTool({name:'present_requests', arguments:{}});
    assert.ok(!result.isError, result.content[0].text);
    const answer = JSON.parse(result.content[0].text);
    assert.equal(picks, 1);
    assert.equal(answer.count, 2);
    const got1 = answer.items.find(item => item.number === 1);
    const got2 = answer.items.find(item => item.number === 2);
    assert.equal(got1.chosen, 'approve');
    assert.equal(got1.state, 'approved');
    assert.equal(got1.stage, 'authorized');
    assert.equal(got1.via, 'channel:codex');
    assert.equal(got1.once, true);
    assert.equal(got2.chosen, 'deny');
    assert.equal(got2.state, 'denied');
    assert.equal(got2.via, 'channel:codex');
    // A redline-free card read back for each item shows the same state in its own repository.
    const card1 = JSON.parse(hostRun(a, ['auth', 'codex', one.request], 0));
    const card2 = JSON.parse(hostRun(b, ['auth', 'codex', two.request], 4));
    assert.equal(card1.state, 'approved');
    assert.equal(card1.stage_text, 'approved, not yet used');
    assert.equal(card2.state, 'denied');
    // The first decision is spent by the original action in repository A; the contract review
    // then records the action's result, and the request is `used` with that result.
    run(a, ['dod', 'check', '--no-run'], 2);
    const used1 = JSON.parse(hostRun(a, ['auth', 'codex', one.request], 4));
    assert.equal(used1.state, 'used');
    assert.equal(used1.result.ok, true);
    assert.match(used1.stage_text, /^used; action result: ok/);
    // The refused item stays denied. A new retry never turns the refusal into a yes: it files a
    // fresh pending request of its own (a new id) and asks again.
    const retried = spawnSync(binary, ['hook', 'pre-tool', '--agent', 'codex'], {cwd:b, env, encoding:'utf8', input:mergeEvent});
    assert.equal(retried.status, 2, retried.stderr + retried.stdout);
    assert.doesNotMatch(retried.stderr, new RegExp(two.request));
    const freshId = retried.stderr.match(/R-\d{8}-[0-9a-f]{6}/)[0];
    assert.notEqual(freshId, two.request);
    assert.equal(JSON.parse(hostRun(b, ['auth', 'codex', two.request], 4)).state, 'denied');
    // A duplicate list delivery changes nothing: the used item is reported as used with its
    // result and is never replayed; the fresh retry request is the only pending item now.
    const again = await client.callTool({name:'present_requests', arguments:{}});
    const replay = JSON.parse(again.content[0].text);
    assert.equal(replay.items.length, replay.count);
    assert.ok(replay.items.some(item => item.request === freshId && item.state === 'pending'), JSON.stringify(replay.items));
    assert.ok(!replay.items.some(item => item.request === one.request && item.chosen), 'the used item is not offered again');
  } finally { await client.close(); }
});

test('numbered list: replying to only one item leaves the other pending and cannot be reused', async t => {
  const {binary, env, host, run, hostRun, list, a, b, mergeEvent} = listFixture(t);
  const [one, two] = list.items;
  // Only item 1 is chosen; item 2 is left pending.
  const client = new Client({name:'fixture', version:'1'}, {capabilities:{elicitation:{form:{}}}});
  client.setRequestHandler(ElicitRequestSchema, async () => ({action:'accept', content:{'1':'Approve once', '2':'Leave pending'}}));
  await client.connect(new StdioClientTransport({command:process.execPath,
    args:[fileURLToPath(new URL('./host.mjs', import.meta.url)), binary, a],
    cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}}));
  try {
    const answer = JSON.parse((await client.callTool({name:'present_requests', arguments:{}})).content[0].text);
    assert.equal(answer.items[0].chosen, 'approve');
    assert.equal(answer.items[0].state, 'approved');
    assert.equal(answer.items[1].chosen, null);
    assert.equal(answer.items[1].unchanged, true);
    assert.equal(JSON.parse(hostRun(b, ['auth', 'codex', two.request], 3)).state, 'pending');
  } finally { await client.close(); }
  // A typed reply naming the list and number without a binding, or with a wrong one, is refused.
  assert.equal(spawnSync(binary, ['-C', b, 'auth', 'codex-reply', two.request, 'approve',
    '--binding', two.binding, '--number', '2'], {cwd:a, env, encoding:'utf8'}).status, 4);
  assert.equal(spawnSync(binary, ['-C', b, 'auth', 'codex-reply', two.request, 'approve',
    '--binding', two.binding, '--list', list.list, '--list-binding', 'f'.repeat(64),
    '--message', list.message, '--number', '2'], {cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}, encoding:'utf8'}).status, 4);
  // Nor a number naming the other item's request.
  assert.equal(spawnSync(binary, ['-C', b, 'auth', 'codex-reply', two.request, 'approve',
    '--binding', two.binding, '--list', list.list, '--list-binding', list.binding,
    '--message', list.message, '--number', '1'], {cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}, encoding:'utf8'}).status, 4);
  assert.equal(JSON.parse(hostRun(b, ['auth', 'codex', two.request], 3)).state, 'pending');
});

test('numbered list: reordering, new requests, expiry and target change never approve wrongly', async t => {
  const {binary, env, host, run, hostRun, list, a, b} = listFixture(t);
  const [one, two] = list.items;
  // A new pending request is added; the old list's binding and message stay fixed to the old two.
  const added = spawnSync(binary, ['auth', 'request', 'owner-decision', '--what', 'A new synthetic decision',
    '--scope', 'new-decision'], {cwd:b, env, encoding:'utf8'});
  assert.equal(added.status, 3, added.stderr + added.stdout);
  const fresh = JSON.parse(hostRun(a, ['auth', 'codex-list'], 3));
  assert.equal(fresh.count, 3);
  assert.notEqual(fresh.binding, list.binding);
  assert.notEqual(fresh.message, list.message);
  // Replying to the OLD list for item 2 (now number 2 of three) still answers item 2's own request;
  // what the old message did not name is the new item, which the old list cannot reach at all.
  const newItem = fresh.items.find(item => item.number === 3);
  const forged = spawnSync(binary, ['-C', b, 'auth', 'codex-reply', newItem.request, 'approve',
    '--binding', newItem.binding, '--list', list.list, '--list-binding', list.binding,
    '--message', list.message, '--number', '3'], {cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}, encoding:'utf8'});
  assert.equal(forged.status, 4, forged.stderr + forged.stdout);
  assert.equal(JSON.parse(hostRun(b, ['auth', 'codex', newItem.request], 3)).state, 'pending');
  // The target changes: repository A's contract file is rewritten so its binding no longer matches
  // the item shown. The old list's reply for that item is refused, and nothing is approved.
  writeFileSync(join(a, '.harness/project.toml'),
    readFileSync(join(a, '.harness/project.toml'), 'utf8').replace('make docs-check', 'other gate'));
  const stale = spawnSync(binary, ['-C', a, 'auth', 'codex-reply', one.request, 'approve',
    '--binding', one.binding, '--list', list.list, '--list-binding', list.binding,
    '--message', list.message, '--number', '1'], {cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}, encoding:'utf8'});
  assert.equal(stale.status, 4, stale.stderr + stale.stdout);
  assert.equal(JSON.parse(run(a, ['auth', 'show', '--json', one.request], 3)).request.state, 'pending');
  // Expiry: a list is time-limited by the approval TTL and its message digest; a reply after
  // the list expired is refused, and nothing is approved. The fresh list names the new item.
  const lists = JSON.parse(readFileSync(join(env.HARNESS_HOME, 'engineers/default/auth-lists.json'), 'utf8'));
  const after = new Date(Date.parse(lists.lists[fresh.list].created) + 6 * 60 * 60 * 1000).toISOString();
  const expired = spawnSync(binary, ['-C', b, 'auth', 'codex-reply', newItem.request, 'approve',
    '--binding', newItem.binding, '--list', fresh.list, '--list-binding', fresh.binding,
    '--message', fresh.message, '--number', '3'],
    {cwd:a, env:{...env, HARNESS_HUMAN_CHANNEL:'codex', HARNESS_NOW: after}, encoding:'utf8'});
  assert.equal(expired.status, 4, expired.stderr + expired.stdout);
  assert.match(expired.stderr, /no longer live|stale/);
  // With the clock back at now, the fresh list is live again and the new item is still pending.
  assert.equal(JSON.parse(hostRun(b, ['auth', 'codex', newItem.request], 3)).state, 'pending');
});
