import test from 'node:test';
import assert from 'node:assert/strict';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StdioClientTransport} from '@modelcontextprotocol/sdk/client/stdio.js';
import {ElicitRequestSchema} from '@modelcontextprotocol/sdk/types.js';
import {mkdtempSync, appendFileSync, rmSync} from 'node:fs';
import {resolve,join} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {spawnSync} from 'node:child_process';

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
  appendFileSync(join(env.HARNESS_HOME,'engineers/default/engineer.toml'),'\n[auth]\nchannels = ["codex"]\n');
  const client=new Client({name:'fixture',version:'1'},{capabilities:{elicitation:{form:{}}}});
  let clicks=0;
  client.setRequestHandler(ElicitRequestSchema, async ({params})=>{
    assert.ok(params.message.includes(id) && params.message.includes(request[4]));
    return ++clicks===1 ? {action:'cancel'} : {action:'accept',content:{}};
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
    assert.equal((await read()).state,'approved');
    assert.equal((await read()).once,true);
    run(binary,request);
    assert.equal((await read()).state,'used');
    assert.equal(clicks,2);
  } finally {await client.close()}
});
