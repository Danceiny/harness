import { atom, Button, Heading, host, plugin, read, set, Stack, Text } from 'orca'
import { revision } from './version.ts'
import type { Action } from './commands'

const message = atom('Pick a trusted workspace. Results open in a new terminal.')
const pending = atom<{action: Action, workspaceId: string} | null>(null)
const busy = atom(false)
const preference = atom<{automatic:boolean, notice?:string}>(
  'harness.pluginUpdate', {automatic:true}, {persist:'storage'})
const updateMessage = atom('')

async function updatePlugin(action: 'check' | 'update' | 'enable' | 'disable') {
  if (read(busy)) return
  set(busy, true)
  set(updateMessage, action === 'update' ? 'Updating… Reopen Harness Tools if it reloads.' : 'Checking…')
  try {
    const result = await plugin.request('harness.update', {action}, {timeoutMs:120000})
    set(updateMessage, result.message)
  } catch {
    set(updateMessage, 'Orca stopped responding or reloaded the plugin. Reopen Harness Tools to check the version.')
  } finally { set(busy, false) }
}

const labels = {
  workbench: 'Install workbench CLI',
  demo: 'Run the double-charge demo',
  review: 'Review handoff & evidence',
  release: 'Install full release · ' + revision,
  source: 'Build from source · ' + revision,
  init: 'Initialize project',
  doctor: 'Check installation',
  brief: 'Resume work',
  cli: 'Open full CLI'
}
async function run(action: Action) {
  if (read(busy)) return
  set(busy, true)
  try {
    set(message, 'Checking the active workspace…')
    const ctx = await host.call('workspace.readContext', undefined, {timeoutMs: 30000})
    if (!ctx?.workspaceId) throw Error('Open an Orca workspace first.')
    const workspaceId = ctx.workspaceId
    const confirmed = read(pending)
    set(pending, null)
    if (['workbench','release','source','init','demo'].includes(action)) {
      if (confirmed?.action !== action || confirmed.workspaceId !== workspaceId) {
        set(pending, {action, workspaceId})
        set(message, ctx.displayName + ' · ' + (action === 'demo'
          ? 'Run a temporary test here? If Harness is missing, download and verify v0.2.3. No agent settings change.'
          : action === 'workbench'
          ? 'Build the plugin CLI on this host? Choose a local workspace. This needs Git and Rust 1.85+ and keeps your global CLI and agent settings.'
          : action === 'init'
          ? 'Write project configuration and agent instructions here?'
          : 'Install on this workspace host, create your engineer and update detected agent settings for this OS user?'))
        return
      }
    }
    set(message, 'Opening the ' + labels[action] + ' terminal…')
    const result = await plugin.request('harness.run', {action, workspaceId}, {timeoutMs: 120000})
    const progress = result.reused
      ? 'Reusing the installation terminal. Close it after it finishes to start a new install.'
      : 'Check the terminal for the actual result.'
    set(message, result.focused ? progress : 'Open the Harness tab in this workspace. ' + progress)
  } catch (e) {
    const detail = String(e)
    set(message, /timeout|timed out|did not answer/i.test(detail)
      ? 'Orca took too long to respond. Look for a new terminal before retrying. An install may still be running.'
      : detail)
  }
  finally { set(busy, false) }
}

export default function Panel() {
  const confirm = read(pending)
  const button = (action: Action) => <Button disabled={read(busy)} onPress={() => run(action)}>{labels[action]}</Button>
  return <Stack gap="md">
    <Heading>Harness</Heading>
    <Text>{read(message)}</Text>
    {confirm ? <Stack gap="sm">
      <Button disabled={read(busy)} onPress={() => run(confirm.action)}>Confirm</Button>
      <Button disabled={read(busy)} variant="ghost" onPress={() => {set(pending,null); set(message,'Cancelled.')}}>Cancel</Button>
    </Stack> : <Stack gap="sm">
      <Heading>Workbench</Heading>
      <Text muted>Use a local workspace. Requires Git and Rust 1.85+.</Text>
      {button('workbench')}
      <Heading>Set up this workspace</Heading>
      <Text muted>Install once per host, then initialize each project once.</Text>
      {button('release')}{button('init')}{button('doctor')}
      <Heading>Continue a task</Heading>
      <Text muted>See the last check, your handoff and the next step.</Text>
      {button('brief')}{button('review')}
      <Heading>Harness plugin · {revision}</Heading>
      <Text>{read(updateMessage) || read(preference).notice || 'Only this plugin updates. The workbench CLI stays unchanged.'}</Text>
      <Button disabled={read(busy)} onPress={() => updatePlugin('check')}>Check for updates</Button>
      <Button disabled={read(busy)} onPress={() => updatePlugin('update')}>Update plugin</Button>
      {read(preference).automatic
        ? <Button disabled={read(busy)} variant="ghost" onPress={() => updatePlugin('disable')}>Stop updates on Orca restart</Button>
        : <Button disabled={read(busy)} variant="ghost" onPress={() => updatePlugin('enable')}>Enable updates on Orca restart</Button>}
      <Heading>More options</Heading>
      {button('cli')}{button('source')}
      <Text muted>Source builds need Git and Rust 1.85+.</Text>
      {button('demo')}
      <Text muted>Optional replay in a temporary checkout. No real payments.</Text>
    </Stack>}
  </Stack>
}
