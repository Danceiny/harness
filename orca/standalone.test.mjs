// Exercise the distributed plugin with only an isolated CLI and its own UI.
import test from 'node:test'
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {mkdirSync,mkdtempSync,existsSync,readFileSync,readdirSync,realpathSync,rmSync,writeFileSync,copyFileSync} from 'node:fs'
import {join,resolve} from 'node:path'
import {tmpdir} from 'node:os'
import {fileURLToPath} from 'node:url'
import {client,installed} from './src/cli.mjs'

const root = fileURLToPath(new URL('../',import.meta.url))
function scratch(t) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(),'harness-orca-')))
  t.after(()=>rmSync(dir,{force:true,recursive:true}))
  return dir
}
function stage(home) {
  const dir = join(home,'plugin')
  execFileSync('/bin/sh',[join(root,'orca/package.sh'),dir],{cwd:home})
  return dir
}

test('Orca ships the workbench without any desktop app files or launch path', t=>{
  const home=scratch(t)
  const dir=stage(home)
  const manifest=JSON.parse(readFileSync(join(dir,'orca-plugin.json')))
  const entry=manifest.contributes.panels.find(p=>p.id==='harness').entry
  assert.ok(existsSync(join(dir,entry)))
  assert.equal(existsSync(join(dir,'apps/desktop')),false)
  const sources=readdirSync(dir,{recursive:true}).filter(f=>/\.(m?js|tsx?|html|json)$/.test(f))
  for (const file of sources) {
    const source=readFileSync(join(dir,file),'utf8')
    assert.ok(!/Harness\.app|harness-desktop|--orca-panel|desktop-v0\.0\.1|\.dmg\b|apps\/desktop\//.test(source),file)
  }
  assert.equal(installed(home,[]).error.kind,'missing')
})

test('missing and old CLIs are explained and a later installation can be retried',async t=>{
  const dir=scratch(t)
  const app=client(()=>installed(dir,[]))
  t.after(()=>app.close())
  const read=async()=> (await app.call('board',{})).value.problem.kind
  assert.equal(await read(),'missing')
  const bin=join(dir,'.local/bin')
  mkdirSync(bin,{recursive:true})
  writeFileSync(join(bin,'harness'),'#!/bin/sh\nexit 2\n',{mode:0o700})
  assert.equal(await read(),'old')
})

test('standalone CLI supports capture, Compact, reversible governance and explicit history promotion', t=>{
  const home=scratch(t)
  const folder=stage(home)
  const cli=resolve(process.env.TEST_HARNESS_CLI || join(root,'target/debug/harness'))
  const bin=join(home,'.local/share/harness/orca/bin')
  mkdirSync(bin,{recursive:true})
  copyFileSync(cli,join(bin,'harness'))
  execFileSync(process.execPath,['--input-type=module','--eval','('+run.toString()+')()'],{
    cwd:folder,timeout:180000,stdio:'inherit',
    env:{HOME:home,HARNESS_HOME:join(home,'.harness'),HARNESS_UPDATE:'off',
      PATH:'/usr/bin:/bin:/usr/sbin:/sbin',GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',
      HARNESS_BIN:'/missing', HARNESS_PROJECT:'wrong', HARNESS_SESSION:'wrong',
      HARNESS_DESKTOP_VIEW:'wrong',HARNESS_DESKTOP_ACCEPT:'wrong',HARNESS_DESKTOP_CONTINUE:'wrong'}
  })
})

async function run() {
  const {strict:assert}=await import('node:assert')
  const {mkdirSync,writeFileSync}=await import('node:fs')
  const {join}=await import('node:path')
  const {registerPanel}=await import('./orca/src/panel.mjs')
  const {orcaDesk}=await import('./apps/workbench/orca-panel.js')
  const handlers=new Map()
  const ctx={panel:{id:'main',surface:'panel',contributionId:'harness'},signal:new AbortController().signal}
  let notify
  const orca={
    plugin:{
      on(_,fn) {notify=fn},
      request(name,input) {return handlers.get(name)(input,ctx)}
    },
    host:{call:async name=>name==='storage.keys'?{keys:[]}:{workspaceId:'here'}},
    panels:{handle:(name,fn)=>handlers.set(name,fn),post:(_,data)=>notify(data)}
  }
  globalThis.window={orca}
  const desk=await orcaDesk(orca,()=>assert.fail('unexpected workspace change'))
  const call=desk.core.invoke
  const team=input=>call('team',{input})
  let stop=registerPanel(orca)
  try {
    assert.deepEqual((await call('board')).board.open,[])
    // A real isolated plugin distribution, worker, CLI and local store.
    const {execFileSync}=await import('node:child_process')
    const stats=(...args)=>execFileSync(join(process.env.HOME,'.local/share/harness/orca/bin/harness'),
      ['telemetry',...args],{cwd:'/',encoding:'utf8'})
    stats('local')
    await call('surface',{root:'',action:'section',result:'success'})
    assert.equal(JSON.parse(stats('preview')).local['ui_orca_section/success'],1)
    stats('purge')
    assert.equal((await team({action:'snapshot'})).joined,false)
    stop()
    // Same disposable test account as rust/tests/desktop_team.rs. No approval is submitted.
    const engineer=join(process.env.HARNESS_HOME,'engineers/default')
    mkdirSync(engineer,{recursive:true})
    writeFileSync(join(engineer,'engineer.toml'),'[engineer]\nid="ada"\nname="Ada"\n[auth]\nchannels = ["desktop"]\nchannel_identity = {desktop="Ada"}\n',{flag:'wx'})
    stop=registerPanel(orca)
    assert.ok((await call('board')).board.channels.includes('desktop'))
    const title='核对 Orca 独立工作台'
    const next='重新打开工作台并追溯依据'
    const input={action:'capture',title,project:'Harness / Orca'}
    await assert.rejects(team(input),{kind:'failed'})
    assert.deepEqual((await call('board')).board.open,[])
    const {task}=await team({...input,confirmed:true})
    assert.match(task,/^T-/)
    assert.equal((await call('board')).board.open[0].id,task)
    await team({action:'checkpoint',task,confirmed:true,message:'在侧栏记录进展',next})
    stop()
    stop=registerPanel(orca)
    assert.equal((await call('board')).board.open[0].id,task)
    const result=await team({action:'compact',task})
    assert.equal(result.task,task)
    assert.ok(result.brief.includes(title)&&result.brief.includes(next))
    assert.ok(await call('handoff',{id:task}))
    console.log('PASS CLI-only board, snapshot, capture, checkpoint, restart, Compact and handoff',task)

    // A panel may view and undo an agent's decision, never submit a review.
    const govern = (action,extra={})=>call('govern',{input:{action,...extra}})
    assert.equal((await govern('overview')).enabled,false)
    await govern('enable',{confirmed:true})
    await call('board')
    const {HOME,HARNESS_HOME,HARNESS_UPDATE,PATH}=process.env
    const cli=join(HOME,'.local/share/harness/orca/bin/harness')
    const review = (action,input)=>JSON.parse(execFileSync(cli,['govern',action,'--request','-','--json'],
      {cwd:'/',env:{HOME,HARNESS_HOME,HARNESS_UPDATE,PATH},input:JSON.stringify(input),encoding:'utf8'}))
    const tasks=[task]
    const {versions}=review('scan',{tasks})
    const {id,revision}=review('review',{tasks,versions,kind:'compact',reason:'Preserve next step',text:next})
    const overview=await govern('overview')
    assert.equal(overview.stats.tasks,1)
    assert.equal(overview.operations[0].text,next)
    await assert.rejects(govern('review',{confirmed:true}),{kind:'failed'})
    await assert.rejects(govern('undo',{id,revision:'stale',confirmed:true}),{kind:'failed'})
    await call('board')
    assert.equal((await govern('overview')).operations[0].active,true)
    await govern('undo',{id,revision,confirmed:true})
    assert.equal((await call('board')).board.open[0].id,task)
    assert.equal((await govern('overview')).operations[0].active,false)

    // A synthetic session from another project. The panel has no project path.
    const cwd=join(HOME,'meters'), folder=join(engineer,'sessions/meters')
    const quote='Check the meter reading again', seen='2026-01-01T00:00:00Z'
    const transcript=join(HOME,'reading.jsonl')
    mkdirSync(join(cwd,'.harness'),{recursive:true})
    mkdirSync(folder,{recursive:true})
    writeFileSync(join(cwd,'.harness/project.toml'),'[project]\nid="meters"\n')
    writeFileSync(transcript,JSON.stringify({type:'user',timestamp:seen,message:{content:quote}})+'\n')
    writeFileSync(join(folder,'reading.json'),JSON.stringify({agent:'claude',id:'reading',cwd,seen,transcript}))
    review('history-scan',{import:false})
    const [source]=review('history-list',{pending:true}).sources
    const {receipt}=review('history-read',{...source,page:0})
    review('history-review',{...source,receipts:[receipt],
      items:[{turn:1,quote,title:'Check meter value',reason:'The original request remains open.'}]})
    const [backlog]=(await govern('overview')).history.backlog
    assert.equal(backlog.project,'meters')
    assert.equal((await call('board')).board.open.length,1)
    const chosen={id:backlog.id,revision:backlog.revision}
    await assert.rejects(govern('history-promote',chosen),{kind:'failed'})
    const promoted=await govern('history-promote',{...chosen,confirmed:true})
    const added=(await call('board')).board.open.find(row=>row.id===promoted.task)
    assert.equal(added.root,cwd)
    assert.equal(added.state,'queued')
    assert.deepEqual((await govern('overview')).history.backlog,[])
    await govern('retention-preview',{confirmed:true})
    await call('board')
    assert.equal((await govern('overview')).retention.last_preview.eligible_days,0)
    await govern('pause',{confirmed:true})
    assert.equal((await govern('overview')).paused,true)
    console.log('PASS panel governance, CLI review, stale selection, undo, promotion, preview and pause',id)

    // Exercise the packaged worker with a disposable CLI and channel.
    const env={HOME,HARNESS_HOME,HARNESS_UPDATE,PATH,HARNESS_SESSION:'worker'}
    const decision = (...args)=>JSON.parse(execFileSync(cli,['decision',...args],
      {cwd,env,encoding:'utf8'}))
    execFileSync(cli,['task','focus',added.id],{cwd,env})
    const offer=decision('propose','--task',added.id,'--question','选择上线窗口',
      '--option','推迟至明早','--option','取消','--evidence','验证需要四十分钟')
    const before=(await call('board')).board
    assert.equal(before.business_decisions[0].id,offer.id)
    const selection={id:offer.id,revision:offer.revision,choice:'推迟至明早'}
    const accepted=await call('choose_decision',selection)
    assert.equal(accepted.status,'accepted')
    await assert.rejects(call('choose_decision',selection))
    const claimed=decision('claim','--id',offer.id,'--receipt',accepted.receipt)
    assert.equal(claimed.status,'claimed')
    const after=(await call('board')).board
    assert.equal(after.business_decisions[0].receipt,accepted.receipt)
    assert.equal(after.business_decisions[0].status,'claimed')
    assert.deepEqual(after.requests,before.requests)
    // Simulate the target's schedule and actually read it back using the CLI.
    const schedule=join(cwd,'schedule.txt')
    writeFileSync(schedule,accepted.choice)
    const {spawnSync}=await import('node:child_process')
    const proof=spawnSync(cli,['prove','--task',added.id,'--label',claimed.evidence_label,
      '--','grep','-Fx',accepted.choice,schedule],{cwd,env,encoding:'utf8'})
    assert.equal(proof.status,0,proof.stderr)
    const evidence=(proof.stdout+proof.stderr).match(/E-\d{8}-[a-f0-9]+/)[0]
    decision('result','--id',offer.id,'--receipt',accepted.receipt,'--status','succeeded',
      '--result',accepted.choice,'--evidence',evidence)
    const [record]=(await call('board')).board.business_decisions
    assert.equal(record.status,'succeeded')
    assert.equal(record.result_evidence,evidence)
    assert.equal(record.result,selection.choice)
    console.log('PASS packaged panel choice, session claim and isolated schedule readback')
  } finally {stop()}
}
