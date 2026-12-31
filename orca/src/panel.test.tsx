import {assert, mockHost, mount, test} from 'orca/testing'
import * as panel from './panel'

test('installation requires confirmation and can be cancelled', async () => {
  const actions: string[] = []
  const host = mockHost({
    results: {'workspace.readContext': {workspaceId:'w', displayName:'example', branch:'main', terminals:[]}},
    requests: {'harness.run': ({action}) => { actions.push(action); return {terminalId:'t', focused:true, reused:false} }}
  })
  const view = await mount(panel, {host})
  await view.press({text:/Install full release/})
  await view.press({text:'Cancel'})
  await view.press({text:/Build from source/})
  assert.deepEqual(actions, [])
  await view.press({text:'Confirm'})
  assert.deepEqual(actions, ['source'])
  assert.deepEqual(view.errors, [])
  assert.deepEqual(view.warnings, [])
  await view.unmount()
})

test('demo and live review are separate terminal actions', async () => {
  const actions: string[] = []
  const host = mockHost({
    results: {'workspace.readContext': {workspaceId:'w', displayName:'sample', branch:'main', terminals:[]}},
    requests: {'harness.run': ({action}) => { actions.push(action); return {terminalId:'t', focused:true, reused:false} }}
  })
  const view = await mount(panel, {host})
  await view.press({text:'Run the double-charge demo'})
  assert.deepEqual(actions, [])
  await view.press({text:'Confirm'})
  await view.press({text:'Review handoff & evidence'})
  assert.deepEqual(actions, ['demo','review'])
  assert.deepEqual(view.errors, [])
  assert.deepEqual(view.warnings, [])
  await view.unmount()
})

test('the independent workbench CLI requires its own local install confirmation', async () => {
  const actions: string[] = []
  const host = mockHost({
    results: {'workspace.readContext': {workspaceId:'w',displayName:'example',branch:'main',terminals:[]}},
    requests: {'harness.run': ({action}) => {actions.push(action);return {terminalId:'t',focused:true,reused:false}}}
  })
  const view = await mount(panel,{host})
  await view.press({text:'Install workbench CLI'})
  assert.deepEqual(actions,[])
  await view.press({text:'Confirm'})
  assert.deepEqual(actions,['workbench'])
  await view.unmount()
})

test('the panel starts with automatic updates off and nothing runs until a click', async () => {
  const actions: string[] = []
  const host = mockHost({requests:{
    'harness.update': ({action}) => {
      actions.push(action)
      return {message:'Reopen Harness Tools.'}
    }
  }})
  const view = await mount(panel,{host})
  assert.deepEqual(actions,[])
  assert.equal(view.find({text:/Enable updates on Orca restart/}),null)
  assert.equal(view.find({text:/Stop updates on Orca restart/}),null)
  assert.ok(view.find({text:'Check for updates'}))
  assert.ok(view.find({text:'Update plugin'}))
  assert.deepEqual(view.errors,[])
  assert.deepEqual(view.refusals,[])
  await view.unmount()
})

test('one click updates only the plugin, with no workspace or terminal', async () => {
  const actions: string[] = []
  const host = mockHost({requests:{
    'harness.update': ({action}) => {
      actions.push(action)
      return {message:'Reopen Harness Tools.'}
    }
  }})
  const view = await mount(panel,{host})
  await view.press({text:'Check for updates'})
  await view.press({text:'Update plugin'})
  assert.deepEqual(actions,['check','update'])
  assert.ok(view.find({text:'Reopen Harness Tools.'}))
  assert.equal(view.host.callsOf('workspace.readContext').length,0)
  assert.equal(view.host.callsOf('terminal.create').length,0)
  assert.deepEqual(view.errors,[])
  assert.deepEqual(view.refusals,[])
  await view.unmount()
})
