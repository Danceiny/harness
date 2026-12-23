import { atom, Button, Heading, host, plugin, read, set, Stack, Text } from 'orca'
import { revision } from './version.ts'
import type { Action } from './commands'

const message = atom('Open a trusted workspace to begin.')
const pending = atom<{action: Action, workspaceId: string} | null>(null)
const busy = atom(false)
const labels = {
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
    const ctx = await host.call('workspace.readContext')
    if (!ctx?.workspaceId) throw Error('Open an Orca workspace first.')
    const workspaceId = ctx.workspaceId
    const confirmed = read(pending)
    set(pending, null)
    if (['release','source','init','demo'].includes(action)) {
      if (confirmed?.action !== action || confirmed.workspaceId !== workspaceId) {
        set(pending, {action, workspaceId})
        set(message, ctx.displayName + ' · ' + (action === 'demo'
          ? 'Run a temporary test here? If Harness is missing, download and verify v0.2.3. No agent settings change.'
          : action === 'init'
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
      <Heading>Two taps. One charge?</Heading>
      <Text>Watch a retry fail. Switch sessions and reuse the same test to prove the fix.</Text>
      {button('demo')}
      <Text muted>Temporary checkout. Needs Git. No model, payment service or project setup.</Text>
      <Heading>Your workspace</Heading>
      {button('brief')}{button('review')}
      <Text muted>Switch agents in this checkout. Ask which claim still needs proof.</Text>
      <Heading>First time here?</Heading>
      <Text muted>Install once per host. Restart your agent, then initialize each project once.</Text>
      {button('release')}{button('init')}{button('doctor')}
      <Text muted>Prefer a source build? Requires Git and Rust 1.85+.</Text>
      {button('source')}{button('cli')}
    </Stack>}
  </Stack>
}
