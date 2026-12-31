export type UpdateAction = 'check' | 'update'
export type UpdateResult = {message: string}
export function updates(version: string):
  (action: UpdateAction) => Promise<UpdateResult>
