// Only terminal UI actions reach the bridge. Automatic reads, demo data and phone
// mirrors do not count. The native side verifies a project against its own board.
export function surface(invoke, live) {
  const writes = new Set(['decide','setup_approvals','accept','continue_task','orca_send'])
  function count(action, ok, root = '') {
    if (!live()) return
    try {
      void Promise.resolve(invoke('surface', {action, result:ok ? 'success' : 'failure', root})).catch(() => {})
    } catch { /* Older or disconnected host. */ }
  }
  async function run(command, args, root) {
    const track = writes.has(command) ||
      (command === 'govern' && args?.input?.action !== 'overview') ||
      (command === 'team' && args?.input?.confirmed === true)
    if (!track || !live()) return invoke(command, args)
    let ok = false
    try {
      const value = await invoke(command, args)
      ok = value?.ok !== false && !value?.busy
      return value
    } finally { count(command, ok, root) }
  }
  return {count,run}
}
