import { updates } from './update.mjs'
import { revision } from './version'
import type { OrcaWorkerApi } from 'orca/worker'
import { commands } from './commands'
import { registerPanel } from './panel.mjs'

let stopHarness: (() => void) | undefined
export function deactivate() {
  stopHarness?.()
  stopHarness = undefined
}

type Terminal = { terminalId: string }

export default function activate(orca: OrcaWorkerApi) {
  stopHarness = registerPanel(orca)
  const update = updates(orca.storage, revision.slice(1))
  // Orca wakes subscribers with the initial workspace, even without a panel.
  // Further events and worker restarts in the same runtime are not a Quit.
  let observed = false
  const observe = () => {
    if (observed) return
    observed = true
    void update('auto').then(result => orca.log(result.message), () => orca.log('Update state unavailable.'))
  }
  orca.events.on('workspace.changed', observe)
  observe()
  orca.panels.handle('harness.update', ({action}, {panel, signal}) => {
    if (panel.surface !== 'panel' || panel.contributionId !== 'harness-tools' || signal.aborted ||
        !['check','update','enable','disable'].includes(action)) throw Error('Unknown update request')
    return update(action)
  })
  // A panel can time out or be remounted while the host is still opening a tab.
  // Share the request until it resolves. Keep the tab id even if the shell renames it.
  const opening = new Map<string, Promise<Terminal>>()
  const installs = new Map<string, string>()

  orca.panels.handle('harness.run', async ({action, workspaceId}, {signal}) => {
    if (typeof action !== 'string' || !Object.hasOwn(commands, action)) throw Error('Unknown action')
    const current = await orca.host.call('workspace.readContext')
    if (!workspaceId || current?.workspaceId !== workspaceId) throw Error('Workspace changed. Try again.')
    if (signal.aborted) throw Error('Request cancelled before opening a terminal.')

    const installing = action === 'release' || action === 'source' || action === 'workbench'
    const slot = JSON.stringify([workspaceId, action === 'workbench'])
    let reused = false
    const open = async (): Promise<Terminal> => {
      const terminal = await orca.host.call('terminal.create', {
        workspaceId, title: 'Harness · ' + action, command: commands[action]
      })
      if (installing) installs.set(slot, terminal.terminalId)
      return terminal
    }
    const existing = installs.get(slot)
    let terminal: Terminal
    if (installing && existing && current.terminals.some(t => t.id === existing)) {
      reused = true
      terminal = {terminalId: existing}
    } else if (installing) {
      const pending = opening.get(slot)
      reused = !!pending
      const request = pending || open()
      opening.set(slot, request)
      try { terminal = await request }
      finally { if (opening.get(slot) === request) opening.delete(slot) }
    } else {
      terminal = await open()
    }

    // A focus failure must never turn a successful launch into a retry.
    let focused = false
    if (!signal.aborted && orca.host.has('terminal.focus')) {
      try {
        const here = await orca.host.call('workspace.readContext')
        if (!signal.aborted && here?.workspaceId === workspaceId) {
          focused = (await orca.host.call('terminal.focus', terminal)).focused
        }
      } catch { /* An older or headless host can still run the command. */ }
    }
    return {terminalId: terminal.terminalId, focused, reused}
  })
}
