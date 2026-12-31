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
    if (clicks===2) return {action:'decline'};
    return {action:'accept',content:{target:clicks===3 ? 'something else' : 'publish'}};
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
    assert.equal((await read()).state,'pending','an unsolicited decline cannot deny publication');
    assert.equal((await call({id})).isError,true,'the wrong target approves nothing');
    assert.equal((await read()).state,'approved');
    assert.equal((await read()).once,true);
    assert.ok(Number.isFinite(Date.parse((await read()).expires)));
    run(binary,request);
    assert.equal((await read()).state,'used');
    assert.equal(clicks,4);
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
      if (clicks === 2) return {action:'decline'};
      return decision === 'decline' ? {action:'accept',content:{decision:'Deny'}} :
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
      assert.equal(clicks, 3);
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
  const prompt = merge().stderr;
  assert.match(prompt, /present_request with id (R-[\da-f-]+).*?without backticks:\napprove \1/s);
  assert.match(read(3).chat.approve, /^approve R-.* once$/);
  assert.match(check(), /approve R-.* once/);
});


test('present_requests shows both repositories as one numbered form, each choice bound to its own option', async t => {
  const binary = resolve(process.env.HARNESS_TEST_BINARY);
  const dir = mkdtempSync(join(tmpdir(), 'harness-mcp-list-'));
  t.after(() => { try { rmSync(dir, {recursive:true, force:true, maxRetries:10, retryDelay:100}); } catch {} });
  const alpha = join(dir, 'alpha');
  const beta = join(dir, 'beta');
  const env = {HOME:dir, PATH:process.env.PATH, HARNESS_HOME:join(dir, 'fixture')};
  function run(file, args, status = 0, cwd = alpha) {
    const result = spawnSync(file, args, {cwd, env, encoding:'utf8'});
    assert.equal(result.status, status, `${file} ${args.join(' ')} in ${cwd}\n${result.stderr}${result.stdout}`);
    return result.stdout;
  }
  for (const [repo, id] of [[alpha,'alpha'],[beta,'beta']]) {
    mkdirSync(repo);
    run('git', ['init', '-q'], 0, repo);
    if (id === 'alpha') run(binary, ['setup', '--name', 'Fixture', '--role', 'tester'], 0, repo);
    run(binary, ['init', '--id', id, '--verify', 'true'], 0, repo);
    writeFileSync(join(repo, 'app.txt'), 'hello\n');
    run('git', ['add', '-A'], 0, repo);
    run('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.invalid', 'commit', '-q', '-m', 'adopt'], 0, repo);
  }
  appendFileSync(join(env.HARNESS_HOME, 'engineers/default/engineer.toml'), '\n[auth]\nchannels = ["codex"]\n');
  // One declared request in alpha, one intercepted merge in beta.
  const asked = run(binary, ['auth', 'request', 'owner-decision', '--what', 'Rename the button'], 3, alpha);
  const askedId = asked.match(/R-\d{8}-[0-9a-f]{6}/)[0];
  const merge = 'gh pr merge 9 --squash -R acme/shop';
  const intercept = spawnSync(binary, ['hook', 'pre-tool', '--agent', 'codex'],
    {cwd: beta, env, encoding:'utf8', input:JSON.stringify({session_id:'fixture', cwd:beta,
      tool_name:'Bash', tool_input:{command:merge}, tool_use_id:'t-merge'})});
  assert.equal(intercept.status, 2, intercept.stderr);
  const mergeId = intercept.stderr.match(/R-\d{8}-[0-9a-f]{6}/)[0];
  const client = new Client({name:'fixture',version:'1'}, {capabilities:{elicitation:{form:{}}}});
  const forms = [];
  let submit;
  client.setRequestHandler(ElicitRequestSchema, async ({params}) => {
    forms.push(params);
    return submit(params);
  });
  await client.connect(new StdioClientTransport({command:process.execPath,
    args:[fileURLToPath(new URL('./host.mjs', import.meta.url)), binary, alpha],
    cwd: alpha, env:{...env, HARNESS_HUMAN_CHANNEL:'codex'}}));
  try {
    const present = () => client.callTool({name:'present_requests', arguments:{}});
    // First form: every option has its own optional field; choose approve for the declared one.
    let chosenKey = null;
    let otherKey = null;
    submit = ({requestedSchema}) => {
      assert.ok(requestedSchema.required === undefined || requestedSchema.required.length === 0,
        'every field is optional: leaving one empty leaves it pending');
      const fields = Object.entries(requestedSchema.properties);
      assert.equal(fields.length, 2, JSON.stringify(requestedSchema));
      assert.ok(fields.every(([, field]) => field.type === 'string' && field.enum.length === 2 &&
        field.enum[0].startsWith('Approve ') && field.enum[1].startsWith('Deny ')));
      // The declared request is the one whose summary names alpha.
      const picked = fields.find(([, field]) => field.title.includes('alpha'));
      otherKey = fields.find(([, field]) => field !== picked)[0];
      chosenKey = picked[0];
      return {action:'accept', content:{[chosenKey]: picked[1].enum[0]}};
    };
    const first = await present();
    assert.ok(!first.isError, first.content[0].text);
    const receipt = JSON.parse(first.content[0].text);
    assert.equal(receipt.options.length, 2);
    const approved = receipt.options.find(o => o.state === 'approved');
    const left = receipt.options.find(o => o.state === 'pending');
    assert.equal(approved.id, askedId);
    assert.equal(approved.via, 'channel:codex');
    assert.equal(approved.once, true);
    assert.equal(left.id, mergeId);
    assert.deepEqual(receipt.unhandled, [{number:left.number, id:left.id}]);
    // Only the option left out went unsubmitted: the other was written once, with its own binding.
    const shown = receipt.options.find(o => o.number === left.number);
    assert.ok(shown.entries[0].approve.includes('codex-reply-list'));
    // Second form offers only the still-pending option; the human declines it.
    submit = ({requestedSchema}) => {
      assert.equal(Object.keys(requestedSchema.properties).length, 1, 'a decided option is not offered again');
      return {action:'decline'};
    };
    const second = JSON.parse((await present()).content[0].text);
    assert.equal(second.options.find(o => o.id === left.id).state, 'pending');
    // Look back by the list's id: the approved item names its next step, the other one waits.
    const read = JSON.parse(run(binary, ['auth', 'codex-list', receipt.list], 3, alpha));
    assert.equal(read.options.find(o => o.id === approved.id).state, 'approved');
    assert.equal(read.options.find(o => o.id === left.id).state, 'pending');
    // A form accept that checks nothing sends nothing.
    submit = () => ({action:'accept', content:{}});
    const third = JSON.parse((await present()).content[0].text);
    assert.equal(third.options.find(o => o.id === left.id).state, 'pending');
    assert.equal(forms.length, 3);
    void otherKey;
  } finally { await client.close(); }
});
