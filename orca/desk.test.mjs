import test from 'node:test'
import assert from 'node:assert/strict'
import {registerDesktop} from './src/desktop.mjs'
import {companion, installed} from './src/companion.mjs'
import {requestDesktop} from '../apps/desktop/ui/orca-request.js'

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
    host:{call:async name => {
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
  const close = registerDesktop(harness, () => ({call, close(){}}))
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
  assert.deepEqual(await plugin.request('harness.desktop',{...input,command:'decide',args:{}}),{reconnect:true})
  assert.equal((await requestDesktop('exec',{},'a')).ok,false)
  assert.equal(writes,0)
})

test('simultaneous cold reads, large unicode replies and one dispatch per action', async t => {
  const big = '工作🙂'.repeat(160000)
  const calls = []
  bridge(t, (command,args) => { calls.push([command,args]); return {ok:true,value:command === 'board' ? big : 1} })
  const results = await Promise.all([requestDesktop('board',undefined,'a'),requestDesktop('team',{operation:'read'},'a')])
  assert.equal(results[0].value,big)
  assert.equal(results[1].value,1)
  assert.deepEqual(calls,[['board',{}],['team',{operation:'read'}]])
})

test('changing workspace hides in-flight data and prevents a stale write', async t => {
  let calls = 0
  const {host} = bridge(t, () => { calls++; host.workspaceId = 'b'; return {ok:true,value:'sensitive'} })
  const result = await requestDesktop('board',{},'a')
  assert.equal(result.ok,false)
  assert.equal(result.value,undefined)
  assert.equal((await requestDesktop('decide',{},'a')).ok,false)
  assert.equal(calls,1)
  assert.equal((await requestDesktop('board',{},'b')).ok,true)
})

test('a dropped continuation never replays an accepted operation', async t => {
  let writes = 0
  const {plugin,close} = bridge(t, () => { writes++; return {ok:true,value:'x'.repeat(130000)} })
  const request = plugin.request
  plugin.request = (name, input) => {
    if (input.more) close()
    return request(name,input)
  }
  await assert.rejects(requestDesktop('team',{},'a'),/restarted/)
  assert.equal(writes,1)
})

test('a missing companion leaves setup available and is rechecked after installation', async () => {
  let checks = 0
  const client = companion(() => { checks++; return installed('/nonexistent','linux') })
  assert.equal((await client.call('board',{})).error.kind,'missing')
  assert.equal((await client.call('board',{})).error.kind,'missing')
  assert.equal(checks,2)
  client.close()
})
