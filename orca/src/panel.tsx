import { atom, Button, Heading, host, plugin, read, set, Stack, Text } from 'orca'
import { revision } from './version.ts'
import type { Action } from './commands'

const message = atom('Open a trusted workspace to begin.')
const pending = atom<{action: Action, workspaceId: string} | null>(null)
const busy = atom(false)
const labels = {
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
    const ctx = await host.call('workspace.readContext')
    if (!ctx?.workspaceId) throw Error('Open an Orca workspace first.')
    const workspaceId = ctx.workspaceId
    const confirmed = read(pending)
    set(pending, null)
    if (['release','source','init'].includes(action)) {
      if (confirmed?.action !== action || confirmed.workspaceId !== workspaceId) {
        set(pending, {action, workspaceId})
        set(message, ctx.displayName + ' · ' + (action === 'init'
          ? 'Write project configuration and agent instructions here?'
          : 'Install on this workspace host, create your engineer and update detected agent settings for this OS user?'))
        return
      }
    }
    await plugin.request('harness.run', {action, workspaceId})
    set(message, 'See terminal “Harness · ' + action + '” for progress and results.')
  } catch (e) { set(message, String(e)) }
  finally { set(busy, false) }
}

export default function Panel() {
  const confirm = read(pending)
  const button = (action: Action) => <Button disabled={read(busy)} onPress={() => run(action)}>{labels[action]}</Button>
  return <Stack gap="md">
    <Heading>Harness</Heading>
    <Text>{read(message)}</Text>
    {confirm ? <Stack gap="sm">
      <Button onPress={() => run(confirm.action)}>Confirm</Button>
      <Button variant="ghost" onPress={() => {set(pending,null); set(message,'Cancelled.')}}>Cancel</Button>
    </Stack> : <Stack gap="sm">
      <Heading>On this host</Heading>
      <Text muted>Already installed? Skip to the project. Choose one install on macOS or Linux. The source build needs Git and Rust 1.85+.</Text>
      {button('release')}{button('source')}{button('doctor')}
      <Heading>In this workspace</Heading>
      <Text muted>After setup, put ~/.local/bin on PATH and restart your agent. Initialize once per repository.</Text>
      {button('init')}{button('brief')}{button('cli')}
    </Stack>}
  </Stack>
}
