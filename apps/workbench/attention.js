// A repo, branch or shared title is not evidence of a shared outcome.
import { matching, queue, queueStep, canRunNext } from './model.js'

export function outcomes(data) {
  const rows = queue(data, 'tracking', '', '', 'default')
  const byId = new Map(rows.map(row => [row.id, row]))
  for (const row of rows) {
    let root = row
    const seen = new Set([row.id])
    while (root.parent && root.lineage_kind !== 'inquiry' && !root.attention?.project) {
      const parent = byId.get(root.parent)
      if (!parent) break
      if (seen.has(parent.id)) { root = row; break }
      seen.add(parent.id)
      root = parent
    }
    row.outcome = root.id
    row.workspace = row.name
    row.name = row.project_name = root.attention?.project || root.associated.project_name || ''
    if (root !== row) (root.steps ??= []).push(row)
  }
  return rows
}

export function deskRows(data, {scope, project = '', query = '', order = 'default', raw = false, selected = '', filter = '', extra = []}) {
  if (!data) return []
  const all = outcomes(data)
  const index = new Map(all.map(t => [t.id,t]))
  let rows
  if (scope === 'attention') {
    rows = queue(data, scope, '', '', 'default')
    const asked = new Set(rows.map(row => row.task))
    // Keep decisions on folded branches. An offer replaces the author's
    // original reminder until the service calls for a review.
    const delegated = new Set(extra.filter(r => r.initiated && r.claim).map(r => r.task))
    rows.push(...extra.filter(r => r.actionable))
    rows.push(...all.filter(t => !asked.has(t.id) &&
      (t.next_action === 'human' || (t.attention?.personal && !delegated.has(t.id)))))
  } else if (scope === 'tracking') {
    rows = all.filter(t => raw || query || t.outcome === t.id || selected === t.key)
    for (const r of extra) {
      const task = r.initiated && index.get(r.task)
      if (task && r.claim?.project) task.project_name=task.name=r.claim.project
      if (task) {
        const target = rows.includes(task) ? task : index.get(task.outcome)
        if (target) (target.related ??= []).push(r)
      } else rows.push(r)
    }
    if (filter === 'claim') rows = extra.filter(r => r.available)
    if (filter === 'mine') rows = rows.filter(r => r.mine || (r.associated && !r.related?.some(c => c.delegated)))
    if (filter === 'involved') rows = extra.filter(r => r.initiated || r.mine || r.transfer)
  } else {
    rows = queue(data,scope,'','','default')
  }
  for (const row of rows) {
    if (!row.associated || row.outcome) continue
    row.workspace = row.name
    row.name = row.project_name = index.get(row.associated.id)?.name ?? row.associated.attention?.project ?? ''
  }
  if (project) rows = rows.filter(row => under(row,project))
  rows = matching(rows, query)
  if (order === 'recent') rows.sort((a,b) => (b.closed || b.updated || b.created || '').localeCompare(a.closed || a.updated || a.created || ''))
  if (order === 'due') rows.sort((a,b) => (Date.parse(due(a)) || Infinity) - (Date.parse(due(b)) || Infinity))
  if (order === 'default' && scope==='tracking') rows.sort((a,b)=>Number(!!b.blocked)-Number(!!a.blocked))
  return rows
}

// Preserve the full ID and path outside the brief's character budget.
export function resumeText(task, doc, brief, tr) {
  const c = doc.compact || {}
  const proof = (doc.acceptance?.items || []).filter(i => i.evidence).map(i => `${i.id} · ${i.evidence}`)
  const line = (zh, en, value) => value && `${tr(zh,en)} · ${value}`
  return [
    task.title, task.id, doc.path, queueStep(task,tr), brief,
    line('当前','Current',c.current), line('决定','Decisions',c.decisions),
    line('检查点','Checkpoint',c.checkpoint), canRunNext(task) ? line('下一步','Next',c.next) : line('原记录','Previous note',c.next),
    ...(c.open || []).slice(0,8).map(i => `[ ] ${i.id} ${i.text}`),
    c.open?.length > 8 && tr(`另有 ${c.open.length - 8} 项，见交接原文`,`${c.open.length - 8} more in handoff`),
    line('参考','References',c.references),
    proof.length && line('历史证据，需核对版本','Recorded evidence, check revision',proof.slice(0,3).join(' · ')),
  ].filter(Boolean).join('\n')
}

export const pathOf = row => (row.claim?.project || row.attention?.project || row.project_name || '')
  .split('/').map(s=>s.trim()).filter(Boolean)
export const initiative = row => pathOf(row).join(' / ')
export const under = (row,path) => !path || initiative(row)===path || initiative(row).startsWith(path+' / ')
export const commitment = row => row.claim?.commitment || row.related?.[0]?.claim?.commitment || row.attention?.commitment
export const due = row => commitment(row) || row.deadline
export const concern = row => row.escalation?.why || row.blocked?.need || row.blocked?.reason ||
  row.progress?.blocked?.need || row.progress?.blocked?.reason || row.steps?.find(s=>s.escalation)?.escalation.why
export const conclusion = row => concern(row) || row.claim?.result || row.attention?.conclusion || row.summary ||
  row.attention?.next || row.goal || row.title

// Local cache of topics and seen revisions only. No prompt, evidence, name
// or task text is retained. Finite history lets new habits supersede old ones.
function key(text) {
  let h=0
  for (const c of text) h=(Math.imul(31,h)+c.codePointAt(0))>>>0
  return h.toString(36)
}
export function attentionMemory(storage,engineer) {
  const id='attention.1.'+key(JSON.stringify([engineer?.id,engineer?.home]))
  let history=[],seen=[]
  try {
    const old=JSON.parse(storage.getItem(id))
    if (Array.isArray(old?.history) && Array.isArray(old?.seen)) ({history,seen}=old)
  } catch {}
  const save=()=>{try { storage.setItem(id,JSON.stringify({history,seen})) } catch {}}
  const context=r=>key(initiative(r) || r.workspace || r.id || '')
  const identity=r=>key(r.key)
  // Checkpoint timestamps and agent activity alone do not change a decision.
  const signature=r=>key(JSON.stringify([r.title,r.state,initiative(r),due(r),conclusion(r),
    ...(r.queue_action ? [r.queue_action,r.queue_until,r.queue_leader] : []),
    r.goal,r.escalation,r.blocked,r.attention,r.claim?.version,r.claim?.owner,r.claim?.status,r.claim?.result,
    r.related?.map(c=>[c.key,c.claim?.version,c.claim?.status,c.claim?.owner,c.claim?.result]),
    r.progress?.source?.stale,r.progress?.evidence,r.progress?.pending_decisions]))
  return {
    ask(r,topic,now=Date.now()) {
      const project=context(r)
      if (history.some(e=>e.project===project && e.topic===topic && e.item===identity(r) && now-e.at<30000)) return
      history=[{project,topic,at:now,item:identity(r)},...history].slice(0,48)
      save()
    },
    prefer(r,peers=[],now=Date.now()) {
      const votes=new Map()
      const add=(topic,weight)=>votes.set(topic,(votes.get(topic)||0)+weight)
      const project=context(r)
      const relevant=new Set([project,...peers.map(context)])
      history.filter(e=>now-e.at<30*86400000 && relevant.has(e.project)).slice(0,16)
        .forEach((e,i)=>add(e.topic,.88**i))
      const hints=peers.length?peers:[r]
      for (const p of hints.slice(0,6))
        for (const [i,topic] of (p.interests || []).entries()) add(topic,.85**i)
      const winner=[...votes].sort((a,b)=>b[1]-a[1])[0]
      return winner?.[1]>=1.7 ? winner[0] : ''
    },
    read(r) {
      seen=[[identity(r),signature(r)],...seen.filter(([k])=>k!==identity(r))].slice(0,400)
      save()
    },
    change(r) {
      const pair=seen.find(([k])=>k===identity(r))
      return !pair?'new':pair[1]===signature(r)?'same':'changed'
    }
  }
}

// At each depth show one conclusion for a project and its next commitment.
// Inspection, search and urgent decisions always reach the underlying records.
export function portfolio(rows,project,memory,order='default') {
  const depth=project ? project.split(' / ').length : 0
  const groups=new Map(), result=[]
  for (const row of rows) {
    const path=pathOf(row)
    if (path.length<=depth) { result.push(row); continue }
    const name=path.slice(0,depth+1).join(' / ')
    let g=groups.get(name)
    if (!g) {
      g={kind:'initiative',key:'initiative:'+name,title:path[depth],project_name:name,items:[]}
      groups.set(name,g)
      result.push(g)
    }
    g.items.push(row)
  }
  for (const g of groups.values()) {
    const risk=g.items.filter(concern)
    const changed=g.items.filter(t=>memory.change(t)!=='same')
    const dates=g.items.filter(t=>commitment(t) && !t.closed && t.claim?.status!=='reported').sort((a,b)=>Date.parse(due(a))-Date.parse(due(b)))
    g.deadline=due(dates[0]||{})
    g.risk=risk
    g.changed=changed
    const layers=['task','module','system','cross_org','platform','company']
    const level=t=>layers.indexOf(t.escalation?.layer || t.layer)
    const highest=items=>items.slice().sort((a,b)=>level(b)-level(a))[0]
    g.topic=memory.prefer(g,g.items)
    // Re-reading stable work must not push a new decision below it.
    g.lead=highest(risk.filter(t=>memory.change(t)!=='same')) || highest(risk) ||
      (g.topic==='delivery' && dates[0]) || highest(changed) || highest(g.items)
    g.name=conclusion(g.lead)
    g.items.sort((a,b)=>Number(!!concern(b))-Number(!!concern(a)) || Number(memory.change(a)==='same')-Number(memory.change(b)==='same'))
  }
  if (order==='default') {
    const rank=r=>r.kind==='initiative' ? r.risk.length ? 0 : r.changed.length ? 1 : 2 :
      concern(r) ? 0 : memory.change(r)==='same' ? 2 : 1
    result.sort((a,b)=>rank(a)-rank(b))
  }
  return result
}

// Question depth, independent of organizational titles. Grouping is always
// reversible. A risk and a pending decision stay reachable at every depth.
export function focusRows(group,topic) {
  if (topic==='delivery') return group.items.slice().sort((a,b)=>
    (Date.parse(due(a)) || Infinity)-(Date.parse(due(b)) || Infinity))
  if (topic==='risk') return group.risk.length ? group.risk : group.items
  if (topic==='evidence') return group.items.flatMap(r=>[r,...(r.steps || [])])
  const subprojects=new Map()
  for (const row of group.items) {
    const child=pathOf(row)[pathOf(group).length] || row.key
    if (!subprojects.has(child)) subprojects.set(child,row)
  }
  return [...subprojects.values()]
}

// Only a single, explicit merge operation can become obsolete when the
// matching PR lands. Titles, free text and other commands confer no authority.
export function mergeTarget(request) {
  if (request.merge_target) return request.merge_target
  // Older CLIs lack the verified target. Never infer obsolescence from text.
  return request.scope?.startsWith('pull-request-merge:') || /\bgh\s+pr\s+merge\b/.test(request.command) ? {} : null
}

export const decisionDue = row => row.due || due(row) || due(row.associated || {})

// The CLI already groups equivalent auth requests ("also"). Never combine
// different grants based on human-readable labels, repository or task alone.
export function management(data, {extra = [], stale = false, now = new Date(), merges = new Map()} = {}) {
  const decisions = [], unverified = [], history = [], risks = []
  const tasks = new Map(data.open.map(t => [t.id,t]))
  const business = data.business_decisions || []
  const seen = new Set()
  function add(row, uncertain = false) {
    if (seen.has(row.key)) return
    seen.add(row.key)
    if (stale || uncertain) unverified.push(row)
    else decisions.push(row)
  }
  for (const entry of business) {
    if (entry.status !== 'pending') {
      history.push(entry)
      continue
    }
    const task = tasks.get(entry.task)
    add({...entry, kind:'business', key:'business:'+entry.id, associated:task},
      !entry.revision || !entry.options?.length || !task)
  }
  for (const row of deskRows(data,{scope:'attention',extra})) {
    if (row.kind === 'request') {
      const target = mergeTarget(row)
      const number = target?.number
      if (number && !stale) {
        const result = merges.get(row.id)
        if (result?.number === number && result.repo && result.repo.toLowerCase() === target.repo?.toLowerCase() &&
            (!target.head || target.head === result.head)) {
          if (result.state === 'MERGED') continue
          if (result.state === 'OPEN') row.pull = result
        }
      }
      add(row,!row.digest || (row.task && !tasks.has(row.task)) || (target && !row.pull))
    } else if (row.kind === 'ask') {
      if (row.status !== 'draft') add(row,!tasks.has(row.task))
    } else if (row.kind === 'shared') {
      if (row.transfer) add(row)
      if (row.claim?.status === 'expired' && !row.claim.owner) add(row,true)
    } else if (row.next_action === 'human' && !business.some(d=>d.task===row.id && d.status==='pending')) {
      add(row)
    }
  }
  const today = now.toDateString()
  for (const task of data.open) {
    const late = Date.parse(due(task)) <= now.getTime()
    if (task.escalation?.why || task.harm === 'now' || late ||
        (task.blocked && commitment(task))) risks.push(task)
  }
  const delivered = data.closed.filter(t => ['done','integrated'].includes(t.state) &&
    new Date(t.closed).toDateString() === today)
  const byDue = row => Date.parse(decisionDue(row)) || Infinity
  decisions.sort((a,b)=>byDue(a)-byDue(b))
  return { decisions, unverified, history, risks, delivered }
}
