// Run against the exact staged Mac bundle with a new, disposable account.
// No registration prompts, agent settings or user tasks participate in the test.
import {mkdtempSync, mkdirSync, writeFileSync, realpathSync, rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {resolve, join} from 'node:path'
import {spawnSync} from 'node:child_process'
import assert from 'node:assert/strict'
import {fileURLToPath} from 'node:url'
import {registerDesktop} from './src/desktop.mjs'
import {companion} from './src/companion.mjs'
import {requestDesktop} from '../apps/desktop/ui/orca-request.js'

const bundle = resolve(process.argv[2] || '.')
if (!bundle.endsWith('/Harness.app')) throw Error('Pass the staged Harness.app path')
if (process.argv[3] !== '--scratch') {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'harness-orca-')))
  try {
    const result = spawnSync(process.execPath, [fileURLToPath(import.meta.url),bundle,'--scratch'], {
      cwd:root, stdio:'inherit', env:{HOME:root, HARNESS_HOME:root, HARNESS_UPDATE:'off',
        PATH:'/usr/bin:/bin:/usr/sbin:/sbin', GIT_CONFIG_GLOBAL:'/dev/null', GIT_CONFIG_NOSYSTEM:'1'}
    })
    assert.equal(result.status,0)
  } finally { rmSync(root,{force:true,recursive:true}) }
} else {
  const root = process.cwd()
  assert.match(root,/\/harness-orca-[a-zA-Z0-9]{6}$/)
  assert.equal(root,process.env.HARNESS_HOME)
  assert.equal(root,process.env.HOME)
  const handlers = new Map()
  const ctx = {panel:{id:'desk',surface:'panel',contributionId:'harness'},signal:new AbortController().signal}
  let notify
  globalThis.window = {orca:{plugin:{
    on(_,fn) {notify = fn},
    request(name,data) {return handlers.get(name)(data,ctx)}
  }}}
  const close = registerDesktop({
    host:{call: async () => ({workspaceId:'here'})},
    panels:{handle:(name,fn) => handlers.set(name,fn),post:(_,data) => notify(data)}
  }, () => companion(() => ({file:join(bundle,'Contents/MacOS/harness-desktop')})))
  async function call(command,args) {
    const reply = await requestDesktop(command,args,'here')
    assert.equal(reply.ok,true,JSON.stringify(reply.error))
    return reply.value
  }
  async function board() {
    const {board,problem} = await call('board')
    assert.ok(board,JSON.stringify(problem))
    return board
  }
  const team = input => call('team',{input})
  try {
    assert.deepEqual((await board()).open,[])
    const snapshot = await team({action:'snapshot'})
    assert.equal(snapshot.enabled,false)
    assert.equal(snapshot.joined,false)
    close()
    // Same scratch fixture as rust/tests/desktop_team.rs. No decision is submitted.
    const engineer = join(root,'engineers/default')
    mkdirSync(engineer,{recursive:true})
    writeFileSync(join(engineer,'engineer.toml'),'[auth]\nchannels = ["desktop"]\n',{flag:'wx'})
    assert.ok((await board()).channels.includes('desktop'))
    const title = '核对 Orca 与 Desktop 的工作台'
    const next = '在另一入口展开项目并核对依据'
    const capture = {action:'capture',title,project:'Harness Desktop v0.0.1'}
    const refused = await requestDesktop('team',{input:capture},'here')
    assert.equal(refused.ok,false)
    assert.deepEqual((await board()).open,[])
    const {task} = await team({...capture,confirmed:true})
    assert.match(task,/^T-/)
    assert.equal((await board()).open[0].id,task)
    await team({action:'checkpoint',confirmed:true,task,message:'已在侧栏记录事项',next})
    close()
    assert.equal((await board()).open[0].id,task)
    const result = await team({action:'compact',task})
    assert.equal(result.task,task)
    assert.ok(result.brief.includes(title) && result.brief.includes(next))
    assert.ok((await call('handoff',{id:task})))
    console.log('PASS new user, board, capture, checkpoint, restart, Compact and handoff',task)
  } finally { close() }
}
