// An Orca frame has no durable DOM storage. Keep the desktop's synchronous
// preference API, backing only its language, time setting and bounded reading
// history (hashed identities, topics and revision hashes) with storage:own.
import { requestWorkbench } from './orca-request.js'

const preference = /^(lang|seconds-per-decision|attention\.1\.[a-z0-9]+)$/
async function preferences(host) {
  const cache = new Map()
  let writes = Promise.resolve()
  try {
    const { keys } = await host.call('storage.keys')
    await Promise.all(keys.filter(key => key.startsWith('desk.') && preference.test(key.slice(5))).map(async key => {
      const { value } = await host.call('storage.get', { key })
      if (typeof value === 'string') cache.set(key.slice(5), value)
    }))
  } catch {} // A denied capability still leaves a usable, session-only desk.
  return {
    getItem: key => cache.get(key) ?? null,
    setItem(key, value) {
      if (!preference.test(key) || cache.get(key) === value) return
      cache.set(key, value)
      writes = writes.then(() => host.call('storage.set', { key: 'desk.' + key, value })).catch(() => {})
    },
  }
}

// Never move a draft, a pending decision or an old reply into a newly focused
// workspace. A new frame starts a fresh worker session, even after switching back.
export async function orcaDesk(orca, onSwitch, request = requestWorkbench) {
  const storage = await preferences(orca?.host)
  let workspaceId, expired = false
  function changed(context) {
    if (expired || !workspaceId || context?.workspaceId === workspaceId) return
    expired = true
    onSwitch()
  }
  orca?.on?.('workspace.changed', ({ context }) => changed(context))

  async function check() {
    if (!orca?.host?.call) throw { kind: 'host' }
    if (expired) throw { kind: 'switched' }
    const context = await orca.host.call('workspace.readContext')
    changed(context)
    if (expired) throw { kind: 'switched' }
    if (!context?.workspaceId) throw { kind: 'workspace' }
    workspaceId = context.workspaceId
  }
  async function invoke(command, args = {}) {
    await check()
    const reply = await request(command, args, workspaceId)
    await check()
    if (!reply?.ok) throw reply?.error ?? { kind: 'failed' }
    return reply.value
  }
  return { storage, locale: orca?.locale, get expired() { return expired }, core: { invoke } }
}
