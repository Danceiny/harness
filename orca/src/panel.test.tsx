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
