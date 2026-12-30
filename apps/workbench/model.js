// What the board means, with no drawing in it. Every rule about what may be called a pass is here.

export const isOpen = item => item.status === 'fail' || item.status === 'unchecked'

// The CLI owns queue eligibility. A deadline alone does not schedule a follow-up.
export const canRunNext = task => task.queue_action == null || task.queue_action === 'execute'
export function queueStep(task, tr, clock = value => value) {
  if (task.closed || task.queue_action == null) return ''
  switch (task.queue_action) {
    case 'execute': return tr('可执行','Can proceed')
    case 'review': return tr('核对验收证据','Review evidence')
    case 'plan': return tr('仅规划','Planning only')
    case 'wait': return Number.isFinite(Date.parse(task.queue_until))
      ? tr('等到 ','Wait until ') + clock(task.queue_until) : tr('等待复查','Waiting for follow-up')
    case 'observe': return tr('到期复查','Follow-up due')
    case 'shared': return task.queue_leader
      ? tr('与 '+task.queue_leader+' 共用执行','Work shared with '+task.queue_leader)
      : tr('共用执行','Shared work')
    case 'blocked': return tr('受阻','Blocked')
    default: return tr('待确认','Needs confirmation')
  }
}

/** A pass counts only on the tree it was reached on. */
export function verdict(item, tree) {
  if (item.status !== 'pass') return ['fail', 'waived', 'skip'].includes(item.status) ? item.status : 'unchecked'
  return tree === 'same' || tree === 'recorded' ? 'pass' : 'stale'
}

/** Where a task stands, as one word: the list, the detail page and the colours all use this one. */
export function standing(task) {
  const { tree, items } = task.acceptance
  if (task.state === 'integrated') return 'integrated'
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

/** Match only visible board records. Never include hidden evidence or handoff contents. */
export function matching(records, query) {
  const terms = query.toLowerCase().trim().split(/\s+/)
  if (!terms[0]) return records
  return records.filter(row => {
    const text = [row.title, row.id, row.root, row.workspace, row.branch, row.project_name, row.what, row.who, row.task, row.priority].join(' ').toLowerCase()
    return terms.every(term => text.includes(term))
  })
}

/** A request and its related task are separate records. Keep a blocked task in the
 * inbox, without duplicating it in the open group of the same view. */
export function queue(data, scope, project, query, order) {
  if (!data) return []
  const tasks = new Map([...data.open, ...data.closed].map(t => [t.id, t]))
  const rows = []
  function add(kind, record, task) {
    const name = task?.project_name || record.project_name || task?.id?.match(/^T-(.+?)-\d{8}-/)?.[1]
      || task?.root?.split('/').filter(Boolean).at(-1) || ''
    if (project && name !== project) return
    const key = kind + ':' + (record.id || record.what) + (kind === 'ask' ? ':' + record.task : '')
    rows.push({ ...record, kind, key, name, associated: task, project_name: name })
  }
  if (['all', 'waiting', 'project'].includes(scope)) {
    for (const r of data.requests) add('request', r, tasks.get(r.task))
  }
  if (scope === 'attention') {
    for (const r of data.requests) add('request',r,tasks.get(r.task))
    for (const a of data.asks) if (/^(用户|本人|user|you)$/i.test(a.who?.trim()||'')) add('ask',a,tasks.get(a.task))
  }
  if (scope === 'tracking') {
    for (const t of data.open) add(t.blocked?'blocked':'open',t,t)
  }
  if (['all', 'waiting', 'project', 'blocked'].includes(scope)) {
    for (const t of data.open) if (t.blocked) add('blocked', t, t)
  }
  if (['all', 'open', 'project'].includes(scope))
    for (const t of data.open) if (!t.blocked) add('open', t, t)
  if (['all', 'asks', 'project'].includes(scope))
    for (const a of data.asks) add('ask', a, tasks.get(a.task))
  if (['all', 'closed', 'project'].includes(scope))
    for (const t of data.closed) add('closed', t, t)
  const found = matching(rows, query)
  if (order === 'recent') found.sort((a, b) => (b.closed || b.updated || b.created || '').localeCompare(a.closed || a.updated || a.created || ''))
  if (order === 'due') found.sort((a, b) => (Date.parse(a.deadline) || Infinity) - (Date.parse(b.deadline) || Infinity))
  return found
}

// Only visible, unchanged records are actionable, even after a background refresh.
export function selectableBlocks(rows, picked) {
  return rows.filter(row => row.kind === 'blocked' && (row.state === 'blocked' || row.previous_block) && !row.closed &&
    row.block_revision && (row.next_action !== 'check' || canRunNext(row)) && (!picked || picked.get(row.id) === row.block_revision))
}

// Only check unambiguous PR numbers, never bare issue IDs.
export function pullNumber(task) {
  const b = task.blocked || task.previous_block
  for (const field of [b?.need,b?.reason,task.title]) {
    const refs = new Set(Array.from((field||'').matchAll(/\bPR\s*#\s*([1-9]\d{0,8})\b/gi), m=>Number(m[1])))
    if (refs.size) return refs.size===1 ? [...refs][0] : null
  }
  return null
}

/** What may be done about one item from the desktop. harness says which; the example is given some. */
export function itemActions(item, tree, demo = false) {
  const act = item.act ?? (demo && item.source === 'task'
    ? { kind: item.evidence?.startsWith('E-') ? 'command' : 'manual', waive: true } : null)
  const how = verdict(item, tree)
  const open = how === 'fail' || how === 'unchecked' || how === 'stale'
  if (!open || item.status === 'not-run') return {}
  const base = item.id.split('@')[0]
  return {
    confirm: ['manual', 'review', 'sign'].includes(act?.kind) ? act : null,
    waive: Boolean(act?.waive),
    cli: act?.kind === 'cli' ? act : null,
    check: act?.check || '',
    handoff: item.source === 'generic' && base === 'handoff',
    approval: item.source === 'generic' && base === 'approvals',
  }
}

/** Whether the task may be closed now: every item settled on the tree as it stands. */
export function closable(task) {
  const { tree, items, accept } = task.acceptance
  if (task.closed || tree !== 'same' || !items.length || accept?.handoff?.length) return false
  return items.every(item => ['pass', 'waived', 'not-run'].includes(item.status) ||
    (item.status === 'skip' && !item.detail?.startsWith('live check')))
}

/** What is still open, for the agent who does the work. */
export function openList(task) {
  const { tree, items } = task.acceptance
  return items.filter(item => item.status !== 'not-run' && ['fail', 'unchecked', 'stale'].includes(verdict(item, tree)))
}

/** The branch the folder is on now, when it is not the one the task was recorded on. */
export function otherBranch(task) {
  const now = task.acceptance.accept?.branch
  return task.branch && now && now !== task.branch ? now : ''
}

export const summaryFits = text => [...text.trim().replace(/\s+/g, ' ')].length >= 8

// An attestation is free text. One note can cite several independent runs.
export function evidenceIds(note = '') {
  if (/^E-[a-zA-Z0-9]+(?:-[a-zA-Z0-9]+)*$/.test(note)) return [note]
  return [...new Set(String(note).match(/(?<![a-zA-Z0-9_-])E-\d{8}-[a-f0-9]{6}(?![a-zA-Z0-9_-])/g) ?? [])]
}

// A check id ends in @<relative path> for a multi-repository task.
// The empty suffix names the root. Keep each verdict and its evidence intact.
export function repositoryChecks(items) {
  const sections = [], groups = new Map()
  for (const item of sorted(items)) {
    const match = item.source === 'generic' && /^(verify|committed|pushed|untouched)@(.*)$/.exec(item.id)
    if (!match) { sections.push({item}); continue }
    const [,rule,path] = match
    let group = groups.get(rule)
    if (!group) {
      group = {rule,rows:[],failed:0}
      groups.set(rule,group)
      sections.push(group)
    }
    group.rows.push({item,path})
    if (item.status === 'fail') group.failed++
  }
  return sections
}

// A successful command describes one run. It never signs off a criterion.
export function runOutcome(run,integrity) {
  if (integrity.state==='altered') return 'altered'
  if (run.timed_out) return 'timeout'
  if (!Number.isInteger(run.exit_code)) return 'unknown'
  return run.exit_code===0 ? 'passed' : 'failed'
}
