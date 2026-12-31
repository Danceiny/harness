import test from 'node:test'
import assert from 'node:assert/strict'
import {installation, updates} from './src/update.mjs'

const hash = 'a'.repeat(64)
const pluginKey = 'danceiny.harness'
const installed = installation('file:///scratch/orca/plugins/' + pluginKey + '/' + hash + '/orca/src/update.mjs')

function fixture() {
  const host = {
    runtime:'first', calls:[], target:'local', status:'updated', next:'1.2.10',
    plugin:{pluginKey, version:'1.2.9', source:{kind:'catalog',contentHash:hash}}
  }
  async function call(...args) {
    if (args[0] === 'status')
      return {target:{kind:host.target},runtime:{runtimeId:host.runtime,reachable:true}}
    if (args[1] === 'list') return {plugins:[{pluginKey:'other.plugin'},host.plugin]}
    host.calls.push(args)
    if (host.status === 'fail') throw Error('private local path')
    return {status:host.status, pluginKey, version:'1.2.10'}
  }
  return Object.assign(host, {start:() => updates(host.plugin.version, installed, call, async()=>host.next)})
}

test('only the installed bundle may target its own local profile', async () => {
  assert.deepEqual(installed, {profile:'/scratch/orca', key:pluginKey, hash})
  assert.equal(installation(import.meta.url), null)
  assert.equal(installation('file:///scratch/plugins/other.harness/'+hash+'/orca/src/update.mjs'), null)
  assert.equal(installation('file:///scratch/plugins/local.harness/dev/orca/src/update.mjs'), null)
  const host = fixture()
  host.target = 'remote'
  await host.start()('update')
  host.target = 'local'
  host.plugin.isDev = true
  await host.start()('update')
  host.plugin.isDev = false
  host.plugin.source.contentHash = 'different'
  await host.start()('update')
  assert.deepEqual(host.calls, [])
})

test('nothing runs in the background: auto, enable, disable and unknown actions never touch the CLI or the network', async t => {
  let fetched = 0
  t.mock.method(globalThis, 'fetch', async () => { fetched++; throw Error('network') })
  const host = fixture()
  const request = host.start()
  for (const action of ['auto', 'enable', 'disable', 'anything']) {
    const result = await request(action)
    assert.match(result.message, /Automatic updates are off/)
  }
  assert.deepEqual(host.calls, [])
  assert.equal(fetched, 0)
})

test('check and update run only when requested, and a check never installs', async () => {
  const host = fixture()
  host.next = '1.2.10'
  assert.match((await host.start()('check')).message, /1.2.10 available/)
  assert.equal(host.calls.length, 0)
  assert.match((await host.start()('check')).message, /1.2.10 available/)
  assert.equal(host.calls.length, 0)
  const request = host.start()
  const results = await Promise.all([request('update'), request('update')])
  for (const result of results) assert.match(result.message, /Updated to 1.2.10/)
  assert.deepEqual(host.calls, [['plugin','update',pluginKey]])
})

test('simultaneous check and update clicks share one install', async () => {
  const host = fixture()
  const request = host.start()
  const results = await Promise.all([request('update'), request('check'), request('update')])
  assert.match(results[0].message, /Updated to 1.2.10/)
  assert.match(results[2].message, /Updated to 1.2.10/)
  assert.deepEqual(host.calls, [['plugin','update',pluginKey]])
})

test('manual retry stays available after approval and failure', async () => {
  const host = fixture()
  host.next = '1.2.10'
  host.status = 'approval'
  assert.match((await host.start()('update')).message, /Review/)
  host.status = 'fail'
  assert.match((await host.start()('update')).message, /retry/)
  host.status = 'up-to-date'
  assert.match((await host.start()('update')).message, /up to date/)
  assert.deepEqual(host.calls, Array(3).fill(['plugin','update',pluginKey]))
})

for (const source of ['local-path','catalog']) test(source + ' cannot downgrade or reinstall the same version', async () => {
  const host = fixture()
  host.plugin.source.kind = source
  for (const next of ['1.2.7','1.2.9','bogus']) {
    host.next = next
    await host.start()('update')
  }
  assert.equal(host.calls.length,0)
  host.next = '1.2.10'
  await host.start()('update')
  assert.deepEqual(host.calls,[['plugin','update',pluginKey]])
})

test('the public community feed is for discovery, never an install URL or approval', async t => {
  const source = {kind:'catalog', contentHash:hash}
  const call = async op => op === 'status'
    ? {target:{kind:'local'},runtime:{runtimeId:'first',reachable:true}}
    : {plugins:[{pluginKey,version:'0.2.18',source}]}
  const entry = {state:'listed',ref:'refs/tags/danceiny/harness/0.2.19',plugins:[pluginKey]}
  t.mock.method(globalThis,'fetch', async url => {
    assert.equal(url,'https://raw.githubusercontent.com/stablyai/orca-community-plugins/main/status.json')
    return {ok:true,json:async()=>({repos:{'danceiny/harness':entry}})}
  })
  const check = updates('0.2.18', installed, call)
  assert.match((await check('check')).message,/0.2.19 available/)
  entry.ref = 'refs/tags/danceiny/harness/v0.2.19'
  assert.match((await check('check')).message,/0.2.19 available/)
  entry.ref = 'refs/tags/another/plugin/0.2.19'
  assert.match((await check('check')).message,/retry/)
  entry.state = 'rejected'
  assert.match((await check('check')).message,/retry/)
})
