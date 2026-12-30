import type { UpdateAction, UpdateResult } from './update.mjs'
import type { Action } from './commands'
declare module 'orca' {
  interface PluginRequests {
    'harness.update': {input: {action: UpdateAction}, output: UpdateResult}
    'harness.run': {input: {action: Action, workspaceId: string}, output: {terminalId: string, focused: boolean, reused: boolean}}
  }
}
