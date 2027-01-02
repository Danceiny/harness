import test from 'node:test'
import assert from 'node:assert/strict'
import {registerPanel} from './src/panel.mjs'
import {requestWorkbench} from '../apps/workbench/orca-request.js'

// Exercise both ends of Orca's bridge without a terminal or the user's home.
function bridge(t, call) {
  const handlers = new Map(), subscribers = new Set()
  const ctx = {panel:{surface:'panel',contributionId:'harness',id:'frame'},signal:new AbortController().signal}
  const host = {workspaceId:'a'}
  const wire = value => JSON.parse(JSON.stringify(value))
  const plugin = {
    on(name, fn) {
      assert.equal(name,'harness.panel')
      subscribers.add(fn)
      return {dispose:() => subscribers.delete(fn)}
    },
    async request(name, input) { return wire(await handlers.get(name)(wire(input),ctx)) }
  }
  const harness = {
    host:{has:()=>false,call:async (name, args) => {
      if (name==='terminal.create') {
        host.launches.push(args)
        return {terminalId:'test'}
      }
      assert.equal(name,'workspace.readContext')
      return {...host}
    }},
    panels:{
      handle:(name,fn) => handlers.set(name,fn),
      post(name, data, target) {
        assert.equal(name,'harness.panel')
        assert.equal(target.panel,ctx.panel.id)
        for (const notify of subscribers) notify(wire(data))
      }
    }
  }
  const close = registerPanel(harness, () => ({call, close(){}}))
  globalThis.window = {orca:{plugin}}
  t.after(() => { close(); delete globalThis.window })
  return {host, ctx, plugin, close}
}

test('the frame alone receives the session token and only named operations are allowed', async t => {
  let writes = 0
  const {ctx,plugin} = bridge(t, () => { writes++; return {ok:true} })
  const input = {workspaceId:'a'}
  ctx.panel.contributionId = 'harness-tools'
  assert.equal((await plugin.request('harness.connect',input)).ok,false)
  ctx.panel.contributionId = 'harness'
  assert.deepEqual(await plugin.request('harness.connect',input),{ok:true})
  assert.deepEqual(await plugin.request('harness.workbench',{...input,command:'decide',args:{}}),{reconnect:true})
  assert.equal((await requestWorkbench('exec',{},'a')).ok,false)
  assert.equal(writes,0)
})

test('simultaneous cold reads, large unicode replies and one dispatch per action', async t => {
  const big = '工作🙂'.repeat(160000)
  const calls = []
  bridge(t, (command,args) => { calls.push([command,args]); return {ok:true,value:command === 'board' ? big : 1} })
  const results = await Promise.all([requestWorkbench('board',undefined,'a'),requestWorkbench('team',{operation:'read'},'a')])
  assert.equal(results[0].value,big)
  assert.equal(results[1].value,1)
  assert.deepEqual(calls,[['board',{}],['team',{operation:'read'}]])
})

test('changing workspace hides in-flight data and prevents a stale write', async t => {
  let calls = 0
  const {host} = bridge(t, () => { calls++; host.workspaceId = 'b'; return {ok:true,value:'sensitive'} })
  const result = await requestWorkbench('board',{},'a')
  assert.equal(result.ok,false)
  assert.equal(result.value,undefined)
  assert.equal((await requestWorkbench('decide',{},'a')).ok,false)
  assert.equal(calls,1)
  assert.equal((await requestWorkbench('board',{},'b')).ok,true)
})

test('a dropped continuation never replays an accepted operation', async t => {
  let writes = 0
  const {plugin,close} = bridge(t, () => { writes++; return {ok:true,value:'x'.repeat(130000)} })
  const request = plugin.request
  plugin.request = (name, input) => {
    if (input.more) close()
    return request(name,input)
  }
  await assert.rejects(requestWorkbench('team',{},'a'),/restarted/)
  assert.equal(writes,1)
})

test('only the current frame can open the fixed organization setup terminal', async t => {
  const {host,plugin} = bridge(t, () => assert.fail('must use a human terminal'))
  host.launches=[]
  const command='enable_org_statistics'
  assert.deepEqual(await plugin.request('harness.workbench',{workspaceId:'a',command,args:{}}),{reconnect:true})
  assert.equal((await requestWorkbench(command,{root:'/other'},'a')).ok,false)
  assert.equal(host.launches.length,0)
  assert.equal((await requestWorkbench(command,{scope:'project; id'},'a')).ok,false)
  assert.equal((await requestWorkbench(command,{scope:'organization'},'a')).ok,true)
  assert.equal(host.launches[0].workspaceId,'a')
  assert.match(host.launches[0].command,/harness telemetry enable --all'/)
  assert.equal((await requestWorkbench(command,{scope:'community'},'a')).ok,true)
  assert.match(host.launches[1].command,/telemetry project --to community'/)
  assert.equal((await requestWorkbench(command,{scope:'project'},'a')).ok,true)
  assert.match(host.launches[2].command,/telemetry project'/)
  host.workspaceId='b'
  assert.equal((await requestWorkbench(command,{scope:'organization'},'a')).ok,false)
  assert.equal(host.launches.length,3)
})
