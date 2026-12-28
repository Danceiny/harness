// What the board means, with no drawing in it. Every rule about what may be called a pass is here.

export const isOpen = item => item.status === 'fail' || item.status === 'unchecked'

/** A pass counts only on the tree it was reached on. */
export function verdict(item, tree) {
  if (item.status !== 'pass') return ['fail', 'waived', 'skip'].includes(item.status) ? item.status : 'unchecked'
  return tree === 'same' || tree === 'recorded' ? 'pass' : 'stale'
}

/** Where a task stands, as one word: the list, the detail page and the colours all use this one. */
export function standing(task) {
  const { tree, items } = task.acceptance
  if (task.state === 'cancelled') return 'cancelled'
  if (task.blocked) return 'blocked'
  if (tree === 'unchecked') return 'unchecked'
  if (tree !== 'same' && tree !== 'recorded') return tree === 'changed' ? 'changed' : 'unknown'
  if (items.some(isOpen)) return 'open'
  if (items.some(item => item.status === 'waived')) return 'waived'
  if (task.closed) return items.length > 0 ? 'accepted' : 'unknown'
  return 'ready'
}

export function counts(task) {
  const all = task.acceptance.items.map(item => verdict(item, task.acceptance.tree))
  return { passed: all.filter(one => one === 'pass').length, total: all.filter(one => one !== 'skip').length }
}

/** The task's own items before the standard ones, and what is open before what is not. */
export function sorted(items) {
  const rank = item => (item.source === 'generic' ? 2 : 0) + (isOpen(item) ? 0 : 1)
  return [...items].sort((a, b) => rank(a) - rank(b))
}

/** What only the human can move: requests to approve, and tasks an agent says are stuck. */
export const waiting = board => board.requests.length + board.open.filter(task => task.blocked).length

/** Minutes as `45m`, `2h10m` or `3d`. */
export function span(minutes) {
  const size = Math.abs(Math.round(minutes))
  if (size < 60) return `${size}m`
  if (size < 2880) return `${Math.floor(size / 60)}h${size % 60 ? `${size % 60}m` : ''}`
  return `${Math.floor(size / 1440)}d`
}

export const minutesBetween = (from, to) => (Date.parse(to) - Date.parse(from)) / 60_000

/** Whether the human has let this app (`desktop` or `phone`) pass on their answers. An older CLI has no such list. */
export const mayAnswer = (board, channel) => Boolean(board.channels?.includes(channel)) && board.requests.every(one => one.digest)

/** A credential's yes lasts as long as its title says, which may be longer than one use. */
export const holds = one => one.origin === 'secret'

/** A red line is approved by typing what it is about. */
export const mustName = one => (one.level === 'red' ? one.target : '')

export const named = (one, typed) => !mustName(one) || typed.trim().toLowerCase() === one.target.toLowerCase()

/** The message that answers a request, for the chat. Harness counts it only as a message of its own. */
export function answer(word, id, target = '') {
  if (!/^R-[\w-]+$/.test(id)) throw new Error(`not a request: ${id}`)
  return word === 'approve' ? ['approve', id, target, 'once'].filter(Boolean).join(' ') : `deny ${id}`
}

/** Match only visible board records. Never include hidden evidence or handoff contents. */
export function matching(records, query) {
  const terms = query.toLowerCase().trim().split(/\s+/)
  if (!terms[0]) return records
  return records.filter(row => {
    const text = [row.title, row.id, row.root, row.branch, row.project_name, row.what, row.who, row.task, row.priority].join(' ').toLowerCase()
    return terms.every(term => text.includes(term))
  })
}
