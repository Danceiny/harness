import {assert, mockHost, mountWorker, test} from 'orca/testing'
import * as main from './worker'
import {commands} from './commands'

test('only fixed commands in the confirmed workspace', async () => {
  const calls: unknown[] = []
  const host = mockHost({results:{
    'workspace.readContext': {workspaceId:'w', displayName:'example', branch:'main', terminals:[]},
    'terminal.create': (p:unknown) => {calls.push(p); return {terminalId:'t'}}
  }})
  const worker = await mountWorker(main, {host})
  for (const action of Object.keys(commands) as (keyof typeof commands)[]) {
    await worker.request('harness.run', {action, workspaceId:'w'})
    assert.deepEqual(calls.at(-1), {workspaceId:'w',title:'Harness · '+action,command:commands[action]})
  }
  for (const input of [{action:'init',workspaceId:'old'}, {action:'constructor',workspaceId:'w'}]) {
    let refused = false
    try { await worker.request('harness.run', input as {action: keyof typeof commands, workspaceId:string}) } catch { refused = true }
    assert.ok(refused)
  }
  assert.equal(calls.length, Object.keys(commands).length)
  assert.deepEqual(worker.refusals, [])
  await worker.deactivate()
})

test('a timed-out install and a second request share the tab even after a rename', async () => {
  const tabs: {id:string, title:string}[] = []
  let created = 0
  let release!: () => void
  const wait = new Promise<void>(resolve => { release = resolve })
  const focused: string[] = []
  const host = mockHost({results:{
    'workspace.readContext': () => ({workspaceId:'w',displayName:'demo',branch:'main',terminals:tabs}),
    'terminal.create': async () => {
      const id = 'tab-' + ++created
      await wait
      tabs.push({id, title:'zsh'})
      return {terminalId:id}
    },
    'terminal.focus': ({terminalId}: {terminalId:string}) => { focused.push(terminalId); return {focused:true} }
  }})
  const worker = await mountWorker(main, {host})
  const install = () => worker.request('harness.run', {action:'release', workspaceId:'w'})
  const first = install()
  const retry = install()
  release()
  const results = await Promise.all([first, retry])
  assert.equal(results[0].terminalId, results[1].terminalId)
  assert.equal(created, 1)
  assert.equal((await install()).reused, true)
  assert.equal(created, 1)
  assert.ok(focused.includes('tab-1'))
  tabs.length = 0
  await install()
  assert.equal(created, 2)
  await worker.deactivate()
})

test('a focus failure never launches the command twice', async () => {
  let opened = 0
  const host = mockHost({results:{
    'workspace.readContext': {workspaceId:'w',displayName:'a',branch:'main',terminals:[]},
    'terminal.create': () => {opened++; return {terminalId:'t'}},
    'terminal.focus': () => { throw Error('window gone') }
  }})
  const worker = await mountWorker(main, {host})
  const result = await worker.request('harness.run', {action:'brief',workspaceId:'w'})
  assert.equal(result.focused,false)
  assert.equal(opened,1)
  assert.ok(commands.brief.includes('harness brief --resume'))
  await worker.deactivate()
})

test('a dev worker cannot update an installed copy or accept commands from other panels', async () => {
  const worker = await mountWorker(main)
  let refused = false
  try { await worker.request('harness.update',{action:'update'},{panel:'harness'}) }
  catch { refused = true }
  assert.ok(refused)
  const result = await worker.request('harness.update',{action:'update'},{panel:'harness-tools'})
  assert.ok(result.message.includes('Settings'))
  await worker.deactivate()
})

test('activation never checks, updates or subscribes to workspace events; only explicit clicks run', async () => {
  const host = mockHost()
  const worker = await mountWorker(main,{host})
  // Activation must leave the host untouched: no CLI, network or storage reads.
  assert.deepEqual(host.calls, [])
  assert.deepEqual(worker.logs, [])
  for (const action of ['auto','enable','disable']) {
    let refused = false
    try { await worker.request('harness.update',{action},{panel:'harness-tools'}) }
    catch { refused = true }
    assert.ok(refused, action + ' must be refused')
  }
  const checked = await worker.request('harness.update',{action:'check'},{panel:'harness-tools'})
  assert.ok(checked.message.includes('Settings'))
  assert.deepEqual(host.calls, [])
  await worker.deactivate()
})
