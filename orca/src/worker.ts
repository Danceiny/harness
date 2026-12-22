import type { OrcaWorkerApi } from 'orca/worker'
import { commands } from './commands'

export default function activate(orca: OrcaWorkerApi) {
  orca.panels.handle('harness.run', async ({action, workspaceId}) => {
    if (typeof action !== 'string' || !Object.hasOwn(commands, action)) throw Error('Unknown action')
    const current = await orca.host.call('workspace.readContext')
    if (!workspaceId || current?.workspaceId !== workspaceId) throw Error('Workspace changed. Try again.')
    return orca.host.call('terminal.create', {
      workspaceId, title: 'Harness · ' + action, command: commands[action]
    })
  })
}
