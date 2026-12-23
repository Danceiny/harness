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
