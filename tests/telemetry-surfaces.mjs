// Exercise the panel adapters against the real CLI in an isolated project.
// No enrollment, GitHub calls, live hosts or process-wide environment changes.
import assert from 'node:assert/strict'
import {test} from 'node:test'
import {mkdtempSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {resolve, join} from 'node:path'
import {spawnSync} from 'node:child_process'
import {workbench} from '../orca/src/workbench.mjs'

const {surface} = await import('data:text/javascript;base64,' +
  readFileSync(new URL('../apps/workbench/surface.js', import.meta.url)).toString('base64'))
const binary = resolve(process.env.HARNESS_TEST_BINARY || 'target/debug/harness')
test('explicit gestures and terminal outcomes only; never fields, polls, demo or arbitrary labels', async t => {
  const cwd = mkdtempSync(join(tmpdir(), 'surface-'))
  t.after(()=>rmSync(cwd,{recursive:true,force:true}))
  const env = {HOME:cwd,TMPDIR:cwd,PATH:'/usr/bin:/bin',HARNESS_HOME:join(cwd,'private'),
    GIT_CONFIG_GLOBAL:'/dev/null',HARNESS_NO_UPDATE:'1'}
  mkdirSync(join(cwd,'.harness'))
  writeFileSync(join(cwd,'.harness/project.toml'),'[project]\nid="demo"\nname="demo"\n')
  const run = (args,ok=true) => {
    const p = spawnSync(binary,args,{cwd,env,encoding:'utf8',timeout:30000})
    assert.equal(p.status===0,ok,JSON.stringify([args,p.error,p.stderr]))
    return p.stdout
  }
  const receipt = (name,result) => ['telemetry','surface','--action',name,'--result',result]
  const preview = () => JSON.parse(run(['telemetry','preview'])).local
  run(receipt('desktop_select','success'))
  run(['telemetry','local'])
  run(receipt('desktop_select','SECRET'),false)
  run(receipt('SECRET','success'),false)
  let live = true
  const seen = []
  const desktop = surface((command,args)=>{
    if (command==='surface') {
      seen.push(args)
      run(receipt('desktop_'+args.action,args.result))
    }
    if (command==='decide') throw Error('denied')
    if (command==='accept') return {ok:false}
    if (command==='govern') return {busy:true}
  },()=>live)
  desktop.count('select',true,cwd)
  await desktop.run('team',{input:{action:'snapshot'}})
  await desktop.run('govern',{input:{action:'overview'}})
  await desktop.run('govern',{input:{action:'batch',request:{project:'SECRET'}}})
  await desktop.run('accept',{step:{text:'SECRET'}},cwd)
  await assert.rejects(desktop.run('decide',{target:'SECRET'}),/denied/)
  live = false
  desktop.count('select',true,cwd)
  assert.deepEqual(seen.map(a=>[a.action,a.result]),[['select','success'],['govern','failure'],['accept','failure'],['decide','failure']])
  assert.ok(!JSON.stringify(seen).includes('SECRET'))
  const panel = workbench(async (args,options)=>{
    if (args[0]==='board') return {code:0,stdout:JSON.stringify({schema:'harness.board/v1',open:[{root:cwd}]})}
    assert.equal(options.cwd,cwd)
    assert.deepEqual(args,receipt('orca_notes','success'))
    return {code:0,stdout:run(args)}
  })
  await panel('board')
  const event = {action:'notes',result:'success',root:cwd}
  await assert.rejects(panel('surface',{...event,root:'/other'}))
  await assert.rejects(panel('surface',{...event,action:'SECRET'}))
  await panel('surface',event)
  // Start the packaged plugin's JSON-RPC entrypoint. Empty checkout -> no focused task.
  mkdirSync(join(cwd,'.config/harness-mcp'),{recursive:true})
  writeFileSync(join(cwd,'.config/harness-mcp/project'),cwd)
  mkdirSync(join(cwd,'.local/share/harness/bin'),{recursive:true})
  symlinkSync(binary,join(cwd,'.local/share/harness/bin/harness'))
  const input = [{method:'initialize'},{method:'tools/call',params:{name:'harness_resume'}}]
    .map((r,i)=>JSON.stringify({jsonrpc:'2.0',id:i+1,...r})+'\n').join('')
  const plugin = spawnSync('python3',[resolve('integrations/chatgpt/server.py')],
    {cwd,env,encoding:'utf8',input,timeout:30000})
  assert.equal(plugin.status,0,plugin.stderr)
  assert.equal(JSON.parse(plugin.stdout.trim().split('\n')[1]).result.isError,true)
  run(receipt('plugin_open','success'))
  const data = preview()
  assert.equal(data['ui_plugin_resume/failure'],1)
  assert.equal(data['ui_plugin_open/success'],1)
  assert.equal(data['ui_desktop_accept/failure'],1)
  assert.equal(data['ui_desktop_decide/failure'],1)
  assert.equal(data['ui_desktop_select/attempts'],1)
  assert.equal(data['ui_orca_notes/success'],1)
  assert.equal(data['ui_desktop_govern/attempts'],1)
  assert.equal(data['ui_desktop_govern/failure'],1)
  assert.doesNotMatch(JSON.stringify(data),/SECRET|ui_desktop_team/)
})
