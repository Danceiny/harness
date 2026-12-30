import type { OrcaWorkerApi } from 'orca/worker'
export type UpdateAction = 'check' | 'update' | 'disable' | 'enable'
export type UpdateResult = {message: string, automatic: boolean}
export function updates(storage: OrcaWorkerApi['storage'], version: string):
  (action: UpdateAction | 'auto') => Promise<UpdateResult>
