import type { Action } from './commands'
declare module 'orca' {
  interface PluginRequests {
    'harness.run': {input: {action: Action, workspaceId: string}, output: {terminalId: string, focused: boolean, reused: boolean}}
  }
}
