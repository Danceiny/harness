import { surface } from './surface.js'
import { feedback } from './feedback.js'
// The acceptance desk. It draws what the harness CLI answered, and passes on the human's yes or no. Text from a
// record only ever becomes a text node: a task title is not markup.
import { icon } from './symbols.js'
import { runOutcome, evidenceIds, repositoryChecks, matching, pullNumber, selectableBlocks, queue, queueStep, canRunNext, counts, holds, isOpen, mayAnswer, minutesBetween, mustName, named, sorted, span, standing, verdict, waiting } from './model.js'
import { WORDS } from './words.js'

const INSTALL = 'curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh'
const SIGNS = { pass: '✓', fail: '✗', waived: '!', skip: '–', unchecked: '·', stale: '?' }
const TONES = { accepted: 'good', ready: 'good', open: 'bad', blocked: 'warn', waived: 'warn' }
// An Orca panel always uses its worker, even if the host is unavailable.
// Only a standalone web preview falls back to the example.
const panel = document.documentElement.hasAttribute('data-orca')
  ? await (await import('./orca-panel.js')).orcaDesk(window.orca, workspaceChanged)
  : null
const tauri = panel ?? window.__TAURI__
const storage = panel?.storage ?? window.localStorage
const onPhone = tauri?.phone === true
const CHANNEL = onPhone ? 'phone' : 'desktop'
const PHONES = '#phones'

const state = {
  lang: (storage.getItem('lang') ?? panel?.locale ?? navigator.language).startsWith('zh') ? 'zh' : 'en',
  board: null, problem: null, readAt: '', page: null, demo: null, frame: 0,
  runs: {}, handoffs: {}, shown: new Set(),
  typed: {}, deciding: '', movedAt: 0,
  phones: null, pairing: { address: '', code: '' }, busy: false,
}
const desktop = Boolean(tauri && !panel && !onPhone)
let ready = false
if (desktop) {
  const shell = document.getElementById('startup')
  // Optional and in parallel with the live load. An old host, missing asset
  // or unreadable summary must never delay or prevent a fresh board.
  import('./snapshot.js').then(async ({showSnapshot})=>{
    if (await showSnapshot(cmd=>tauri.core.invoke(cmd),shell,state.lang))
      window.dispatchEvent(new CustomEvent('harness-snapshot'))
  }).catch(()=>{})
}
const words = () => WORDS[state.lang]
const usage = surface((cmd,args)=>tauri.core.invoke(cmd,args),
  ()=>Boolean(tauri && !onPhone && !state.demo && !panel?.expired))
function perform(cmd, args) {
  const id = args?.step?.id ?? args?.id
  const root = id && state.board?.open?.find(task => task.id === id)?.root
  return usage.run(cmd, args, root || '')
}

// --- where the documents come from ---------------------------------------------------------

const frame = () => state.demo?.frames[state.frame]
const board = () => frame()?.board ?? state.board
/** The example is read at the moment it was recorded, or everything in it would be overdue. */
const now = () => frame()?.board.at ?? new Date().toISOString()

async function ask(kind, id, root) {
  if (state.demo) {
    const found = frame()[kind][id]
    if (!found) throw new Error(id)
    return found
  }
  // Orca validates JSON before dispatch. Handoff has no workspace argument.
  return tauri.core.invoke(kind, kind === 'handoff' ? { id } : { id, root })
}

// Polls change the snapshot time even when no task changed. A time tick must
// not reset the inspector, an expanded run or the keyboard's current target.
const boardContent = value => JSON.stringify({...value,at:undefined})
let readingBoard
function receive(reading, force=false) {
  const previous = state.board
  const recovered = Boolean(state.problem)
  state.problem = reading.problem ?? null
  if (reading.board) {
    state.readAt = new Date().toISOString()
    if (previous && !force && !recovered && !state.problem && boardContent(previous) === boardContent(reading.board)) {
      const stamp = document.querySelector('.identity small')
      if (stamp && !state.demo && stamp.textContent!==syncTime()) stamp.textContent = syncTime()
      return
    }
    const list = one => JSON.stringify([one?.requests.map(({ id, digest }) => [id, digest]),
      one?.business_decisions?.map(({id,revision,status})=>[id,revision,status])])
    if (state.board && list(state.board) !== list(reading.board)) state.movedAt = performance.now()
    // A refresh may remove the selected task from the open list. Explain where it went
    // without switching filters or interrupting a draft.
    if (!onPhone && !state.demo && selected.startsWith('open:')) {
      const moved = reading.board.closed.find(t => t.state === 'integrated' && selected === 'open:' + t.id)
      if (moved) say(tr(`「${moved.title}」已合并关单，可在「已结束」查看。`, `${moved.title} merged and closed. See Closed.`), 'success')
    }
    state.board = reading.board
    // A failed first connection also leaves the team snapshot unavailable.
    // Recover both views together instead of replacing an open task on the next tick.
    if (recovered && !state.demo && !state.problem) collaboration?.reload(true)
    if (!state.demo) {
      const id = state.page
      const find = doc => id && doc && (doc.open.find(t=>t.id===id) || doc.closed.find(t=>t.id===id))
      const old = find(previous), next = find(reading.board)
      const sameOwner = previous && JSON.stringify(previous.engineer)===JSON.stringify(reading.board.engineer)
      if (!sameOwner) {
        forget()
        if (section === 'governance') governance?.reload()
      }
      else {
        // Keep at most the visible detail across snapshots. Never carry a
        // revision into another checkout or across an open/closed transition.
        for (const key of Object.keys(state.handoffs))
          if (key!==id || !old || !next || old.root!==next.root || old.closed!==next.closed) delete state.handoffs[key]
        if (next && state.handoffs[id] && (force || recovered || JSON.stringify(old)!==JSON.stringify(next)))
          loadHandoff(id,true)
      }
      if (onPhone && id && id!==PHONES && !state.handoffs[id]) loadHandoff(id)
    }
  }
  draw()
}

async function refresh(mode) {
  if (!tauri || panel?.expired) return
  if (readingBoard) {
    if (mode!=='write' && mode!=='restore') return readingBoard
    await readingBoard
    if (panel?.expired) return
  }
  const quiet = mode==='poll' || mode==='restore'
  refreshing = !quiet
  slow = false
  const timer = !state.board && setTimeout(() => { slow = true; draw() }, 4000)
  if (!quiet && !state.board) draw()
  const current = (async()=>{
    let reading
    try { reading = await tauri.core.invoke('board') }
    catch (error) { reading = {problem:{ kind:error?.kind ?? 'failed', text:wrong(error) }} }
    finally { clearTimeout(timer); refreshing=false }
    if (!panel?.expired) receive(reading,!quiet)
  })()
  readingBoard=current
  try { await current }
  finally { if (current===readingBoard) readingBoard=undefined }
}

/** The desktop's side of pairing: every command answers with the whole list. */
async function phones(command = 'phones', given = {}) {
  try {
    state.phones = await tauri.core.invoke(command, given)
  } catch (error) {
    say(wrong(error), 'error')
  }
  draw()
}

/** The phone's side. `scan` opens the camera and answers with what the code held. */
async function join(command) {
  if (state.busy) return
  state.busy = true
  draw()
  try {
    if (command === 'scan') Object.assign(state.pairing, await tauri.core.invoke('scan'))
    await tauri.core.invoke('pair', state.pairing)
    state.pairing = { address: '', code: '' }
    say('')
  } catch (error) {
    if (error?.kind !== 'cancelled') say(words().pairing[error?.kind] ?? wrong(error))
  }
  state.busy = false
  await refresh()
}

async function leave() {
  if (!confirm(words().leaveComputerAsk)) return
  await tauri.core.invoke('leave')
  Object.assign(state, { board: null, page: null })
  forget()
  await refresh()
}

// Every frame of the example is another moment: nothing read in one is true in the next.
function forget() {
  Object.assign(state, { runs: {}, handoffs: {}, shown: new Set() })
  governance?.reset()
}

async function decide(one, approve) {
  const w = words()
  if (state.demo) return say(w.pretend)
  if (state.problem) return say(w.stale)
  // Another card may have slid under the pointer a moment ago.
  if (performance.now() - state.movedAt < 700) return say(w.moved)
  if (state.deciding) return
  state.deciding = one.id
  draw()
  try {
    await perform('decide', { id: one.id, digest: one.digest, what: one.what, approve, target: approve ? (state.typed[one.digest] ?? '').trim() : '' })
    say(!approve ? w.denied(one.what) : holds(one) ? w.approvedTerms(one.what) : w.approved(one.what), 'success')
  } catch (error) {
    say(wrong(error), 'error')
  }
  state.deciding = ''
  await refresh('write')
}

async function example() {
  try {
    state.demo = await (await fetch('demo.json')).json()
  } catch (error) {
    return say(wrong(error), 'error')
  }
  resetDesk()
  forget()
  Object.assign(state, { frame: 0, page: null })
  draw()
}

const wrong = error => (error?.kind === 'old' ? words().old : String(error?.text ?? error))

async function loadHandoff(id, replace=false) {
  const bucket = state.handoffs
  const old = bucket[id]
  if (old?.reading && !replace) return
  const pending = { ...(old?.text!==undefined ? old : {}), reading:true, problem:undefined }
  bucket[id] = pending
  if (!replace) draw()
  try {
    const result = await ask('handoff', id)
    if (bucket[id] !== pending || bucket!==state.handoffs) return
    bucket[id] = result
  } catch (error) {
    if (bucket[id] !== pending || bucket!==state.handoffs) return
    bucket[id] = { ...pending, reading:false, problem:wrong(error) }
  }
  if (state.page===id) draw()
}

// Read again each time it is opened: whether the record still matches its digest can change.
async function readRun(id, root, key) {
  const runs = state.runs
  const pending = runs[key] = {reading:true}
  try {
    const result = await ask('evidence', id, root)
    if (runs[key]===pending) runs[key] = result
  } catch (error) {
    if (runs[key]===pending) runs[key] = {problem:wrong(error)}
  }
}

async function toggleProof(key, refs, root) {
  if (state.shown.delete(key)) return draw()
  const task = visible.find(t=>t.key===selected)
  if (!state.demo && !onPhone && task) review.memory().ask(task,'evidence')
  state.shown.add(key)
  // One click explains a criterion. Don't start an unbounded number of
  // subprocesses for long machine-written notes.
  const first = refs.slice(0,3).map(ref=>readRun(ref.id,root,ref.key))
  draw()
  await Promise.all(first)
  if (first.length && state.shown.has(key)) draw()
}

// --- drawing -------------------------------------------------------------------------------

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag)
  for (const [name, value] of Object.entries(props)) {
    if (value === undefined || value === false) continue
    if (name.startsWith('on')) node.addEventListener(name.slice(2), value)
    else node.setAttribute(name, value === true ? '' : value)
  }
  node.append(...drawn(children))
  return node
}

/** Lists may hold lists, and `condition && node` may leave no node. */
const drawn = children => children.flat(Infinity).filter(child => child || child === 0)

const button = (key, label, onclick, props = {}) => el('button', { type: 'button', 'data-key': key, onclick, ...props }, label)
const dot = (...parts) => parts.filter(Boolean).join(' · ')
const clock = iso => new Date(iso).toLocaleString(state.lang, { dateStyle: 'medium', timeStyle: 'short' })
const fields = pairs => el('dl', {}, pairs.filter(([, value]) => value).map(([name, value]) => [el('dt', {}, name), el('dd', {}, value)]))

function due(task) {
  if (!task.deadline || task.closed) return ''
  const left = minutesBetween(now(), task.deadline)
  return left < 0 ? words().overdue(span(left)) : words().due(span(left))
}

function ago(time) {
  const passed = minutesBetween(time, now())
  return passed < 1 ? words().justNow : words().ago(span(passed))
}

function stands(task) {
  const { passed, total } = counts(task)
  return words().standing[standing(task)](passed, total)
}

const message = document.getElementById('said')
// Android shares this module but has only the status text in phone.html.
const notices = onPhone ? null : desktopNotices()
function desktopNotices() {
  const closeNotice = document.getElementById('dismiss-feedback')
  const notices = feedback((text, kind, remaining) => {
    message.textContent = text
    message.dataset.kind = kind
    message.scrollTop = 0
    message.tabIndex = text ? 0 : -1
    document.getElementById('remaining').textContent = remaining
      ? tr('还有 ' + remaining + ' 条错误', remaining + (remaining === 1 ? ' more error' : ' more errors')) : ''
    closeNotice.hidden = !text
    closeNotice.setAttribute('aria-label',tr('关闭当前提示','Dismiss notification'))
  })
  closeNotice.onclick = notices.dismiss
  return notices
}

let phoneTimer
function say(text, kind) {
  if (panel?.expired) return
  if (!onPhone) return notices.show(text, kind)
  message.textContent = text
  clearTimeout(phoneTimer)
  if (text) phoneTimer = setTimeout(() => say(''), 12_000)
}

function answers(one) {
  const w = words()
  if (!state.demo && !mayAnswer(board(), CHANNEL)) {
    if (!onPhone) return [
      button('check-access',w.refresh,refresh,{disabled:refreshing}),
      button('enable-approvals',tr('开启直接审批','Enable decisions'),async () => {
        try {
          await perform('setup_approvals')
          await refresh()
        } catch (error) { say(wrong(error), 'error') }
      }),
    ]
    return []
  }
  const busy = state.deciding !== '' || Boolean(!state.demo && state.problem)
  const typed = () => state.typed[one.digest] ?? ''
  const yes = button(`approve-${one.id}`, holds(one) ? w.approveTerms : w.approve, () => decide(one, true), { class: 'yes', disabled: busy || !named(one, typed()) })
  const field = mustName(one) && el('input', {
    type: 'text', 'data-key': `target-${one.id}`, value: typed(), autocomplete: 'off', spellcheck: 'false',
    placeholder: w.typeTarget(one.target), 'aria-label': w.typeTarget(one.target),
    oninput: event => {
      state.typed[one.digest] = event.target.value
      yes.disabled = busy || !named(one, typed())
    },
  })
  return [field, button(`deny-${one.id}`, w.deny, () => decide(one, false), { disabled: busy }), yes]
}

function requestCard(one) {
  const w = words()
  const task = [...board().open, ...board().closed].find(task => task.id === one.task)
  return el('article', { class: 'card warn' },
    el('h3', {}, one.what),
    el('p', { class: 'dim' }, dot(one.project_name, task?.title, ago(one.created))),
    // What harness read itself, apart from what the asker says: nobody checked the second part.
    fields([
      [w.why, one.reason], [w.target, one.target], [w.command, one.command && el('code', {}, one.command)],
      ...(one.facts ?? []).map(fact => [w.read, fact]),
    ]),
    one.plan && el('p', { class: 'dim' }, w.unchecked),
    fields([
      [w.impact, one.plan?.impact],
      [w.rollback, one.plan?.rollback || (one.plan?.no_rollback && `${w.noUndo}: ${one.plan.no_rollback}`)],
      [w.evidence, one.plan?.evidence],
    ]),
    el('footer', {},
      el('span', { class: 'id' }, one.id),
      answers(one)))
}

/** How to have buttons that answer, for who has not allowed them yet. */
function allowBox() {
  const w = words()
  if (state.demo || !board().channels || mayAnswer(board(), CHANNEL)) return null
  return el('div', { class: 'dim' }, el('p', {}, onPhone ? w.allowPhone : w.allow), el('pre', { tabindex: '0' }, `harness auth channel ${CHANNEL}`))
}

function blockedCard(task) {
  const w = words()
  return el('article', { class: 'card warn' },
    el('h3', {}, task.title),
    fields([[w.needs, task.blocked.need], [w.reason, task.blocked.reason], [w.recommends, task.blocked.recommend]]),
    el('footer', {}, el('span', { class: 'id' }, task.id), button(`open-${task.id}`, w.details, () => go(task.id))))
}

function taskRow(task) {
  if (task.acceptance.tree === 'deferred' && task.state !== 'integrated') {
    return el('li', {}, button('task-' + task.id, [
      el('span', { class: 'title' }, task.title),
      el('span', { class: task.blocked ? 'warn' : 'priority' }, task.blocked ? tr('受阻', 'Blocked') : task.priority),
      el('span', { class: 'dim' }, dot(queueStep(task,tr,clock),task.root.split('/').pop(), task.branch, due(task))),
    ], () => go(task.id), { class: 'row' }))
  }
  const { passed, total } = counts(task)
  const stand = standing(task)
  const own = sorted(task.acceptance.items).filter(isOpen)
  const missing = stand === 'open' && own.slice(0, 2).map(item => item.text).join(' / ') + (own.length > 2 ? ` +${own.length - 2}` : '')
  return el('li', {}, button(`task-${task.id}`, [
    el('span', { class: 'title' }, task.title),
    el('span', { class: `stand ${TONES[stand] ?? ''}` }, stands(task)),
    el('span', { class: 'dim' }, dot(queueStep(task,tr,clock),task.root.split('/').pop(), task.closed ? ago(task.closed) : due(task))),
    missing && el('span', { class: 'missing' }, `✗ ${missing}`),
    !task.closed && total > 0 && stand === 'open' && el('progress', { max: total, value: passed, 'aria-label': stands(task) }),
  ], () => go(task.id), { class: 'row' }))
}

function overview() {
  const w = words()
  const { requests, asks, open, closed } = board()
  const blocked = open.filter(task => task.blocked)
  const section = (title, body) => el('section', {}, el('h2', {}, title), body)
  return [
    section(w.decide, waiting(board()) === 0
      ? el('p', { class: 'dim' }, w.nothing)
      : [requests.map(requestCard), blocked.map(blockedCard), requests.length > 0 && allowBox()]),
    section(w.work, open.length === 0 ? el('p', { class: 'dim' }, w.noWork) : el('ul', {}, open.map(taskRow))),
    asks.length > 0 && section(w.others, el('ul', { class: 'plain' }, asks.map(one => el('li', {}, one.what, el('span', { class: 'dim' }, ` · ${one.who}`))))),
    closed.length > 0 && section(w.recent, el('ul', {}, closed.slice(0, 8).map(taskRow))),
  ]
}

function runBox(id, key, tree, root, number) {
  const w = words()
  const run = state.runs[key]
  const prefix = tr('记录 '+number,'Run '+number)
  const load = async()=>{
    const result = readRun(id,root,key)
    draw()
    await result
    draw()
  }
  if (!run) return el('div',{class:'run'},button('read-'+key,tr('查看','Read ')+prefix,load))
  if (run.reading) return el('div', { class:'run dim', role:'status' }, tr('正在读取检查记录…','Reading the run…'))
  if (run.problem) return el('div', { class:'run', role:'alert' },
    prefix+' · '+tr('未能读取这次运行，无法核实结果。','Could not verify this run.'),
    button('retry-'+key,tr('重试','Retry'),async()=>{
      await refresh('restore')
      if (state.runs[key]===run) await load()
    }),
    el('details',{},el('summary',{},tr('错误详情','Error details')),run.problem))
  const { evidence: made, integrity } = run
  const outcome = runOutcome(made,integrity)
  const heading = {
    altered:tr('记录已改动，请勿采信','Record changed. Do not rely on it.'),
    timeout:tr('运行超时','Run timed out'), failed:tr('当时运行失败','Run failed'),
    passed:tr('当时运行成功','Run succeeded'), unknown:tr('没有明确的运行结果','Run outcome unknown'),
  }[outcome]
  const limit = tree==='changed' ? tr('此后代码有变动，需在当前版本重新核对。','Code has changed. Recheck the current version.') :
    tree==='unknown' ? tr('无法核实是否适用于当前版本。','Could not confirm the revision.') : ''
  return el('div', { class:'run' },
    el('strong',{class:outcome==='passed' ? '' : 'bad'},prefix+' · '+heading),
    txt(' · '+clock(made.started),'dim'),
    outcome!=='altered' && limit && el('p',{},limit),
    integrity.state!=='verified' && outcome!=='altered' && el('p',{class:'bad'},w.integrity[integrity.state] || tr('记录完整性未知','Record integrity unknown')),
    el('details',{'data-key':'raw-'+key},
      el('summary',{},tr('命令、版本和日志','Command, revision and log')),
      el('code',{},made.command),
      el('p',{class:'dim'},dot(made.timed_out ? w.timedOut : w.exit(made.exit_code), w.took(made.duration_s),
        made.head && w.at(made.head.slice(0,12)), made.dirty && w.dirty)),
      integrity.state==='verified' && el('p',{class:'dim'},w.integrity.verified),
      run.output ? el('pre',{tabindex:'0','data-key':'log-'+key},run.output) : el('p',{class:'dim'},w.noOutput),
      run.output && !run.output_complete && el('p',{class:'dim'},w.cut,' ',el('code',{},'harness evidence show '+id+' --log')),
      el('p',{class:'id'},id)))
}

function itemRow(item, tree, root, acts, label = item.text, taskId = state.page) {
  const w = words()
  const how = verdict(item,tree)
  const ids = evidenceIds(item.evidence)
  const key = JSON.stringify([root,taskId,item.id,ids])
  const refs = ids.map(id=>({id,key:JSON.stringify([key,id])}))
  const shown = state.shown.has(key)
  const note = ids.length===1 && item.evidence===ids[0] ? '' : (item.evidence || '')
  const explanation = ids.reduce((text,id,i)=>text.replaceAll(id,tr('记录 ','Run ')+(i+1)),note)
  const actions = acts?.buttons || []
  const review = actions.length>0 && how==='stale'
  const hasProof = ids.length>0 || Boolean(note) || review
  const caption = shown ? tr('收起依据','Hide evidence') :
    ids.length ? tr('查看依据 · '+ids.length+' 次运行','View evidence · '+ids.length+(ids.length===1?' run':' runs')) :
    note ? tr('查看核对说明','View review note') : tr('人工复核','Manual review')
  const buttons = [
    hasProof && button('run-'+item.id,caption,()=>toggleProof(key,refs,root),
      {'aria-expanded':String(shown),'aria-label':caption+' · '+label}),
    ...(!review ? actions : []),
  ].filter(Boolean)
  return el('li',{class:'item '+how},
    el('span',{class:'sign','aria-hidden':'true'},onPhone ? SIGNS[how] : icon(({pass:'tick',fail:'close',skip:'minus',waived:'minus',stale:'history'})[how] || 'circle',13)),
    el('div',{},
      el('span',{title:label!==item.text ? item.text : undefined},label,el('span',{class:'how'},w.verdict[how])),
      item.status==='waived' && el('p',{class:'dim'},dot(item.why,item.waived_until && w.until(clock(item.waived_until)))),
      acts?.notes),
    buttons.length>0 && el('div',{class:'itemactions'},buttons),
    shown && explanation && el('p',{class:'run-note'},explanation),
    shown && refs.map(({id,key},i)=>runBox(id,key,tree,root,i+1)),
    shown && review && el('details',{class:'manual-review','data-key':'manual-'+item.id},
      el('summary',{},tr('人工复核','Manual review')),
      el('p',{class:'dim'},tr('请核对当前版本。旧记录只说明当时的情况。','Check this version before signing off. Prior runs describe earlier work.')),
      el('div',{class:'itemactions'},actions)))
}

function handoffBox(id) {
  const w = words()
  const got = state.handoffs[id]
  if (!got || (!got.problem && got.text === undefined)) return el('p', { class: 'dim' }, tr('正在读取交接记录…', 'Reading handoff…'))
  if (got.problem && got.text === undefined) return el('p', { class: 'bad' }, got.problem)
  if (!got.text) return el('p', { class: 'dim' }, w.noHandoff)
  const last = got.checkpoints?.at(-1) ?? ''
  const [at, ...note] = last.split(' ')
  return [
    got.problem && el('p',{class:'revision-hint',role:'alert'},tr('更新失败，保留上次记录。','Refresh failed. Showing the last record.'),
      button('retry-notes',tr('重试','Retry'),() => loadHandoff(id))),
    last && el('blockquote', {}, note.join(' '), el('footer', { class: 'dim' }, Number.isNaN(Date.parse(at)) ? at : clock(at))),
    el('details', { 'data-key': 'handoff' }, el('summary', {}, w.whole), el('pre', { tabindex: '0', 'data-key': 'handoff-text' }, got.text)),
  ]
}

function detail(task) {
  const w = words()
  const deferred = task.acceptance.tree === 'deferred'
  const loaded = state.handoffs[task.id]
  if (deferred && loaded?.acceptance) task = { ...task, acceptance: loaded.acceptance }
  const { items, tree } = task.acceptance
  const pending = tree === 'deferred'
  const own = sorted(items.filter(item => item.source !== 'generic'))
  const generic = sorted(items.filter(item => item.source === 'generic'))
  const passed = generic.filter(item => verdict(item, tree) === 'pass').length
  const list = some => el('ul', { class: 'items' }, some.map(item => itemRow(item, tree, task.root)))
  return [
    el('h1', {}, task.title),
    el('p', { class: `stand ${TONES[standing(task)] ?? ''}` }, dot(pending && task.state !== 'integrated' ? task.priority : stands(task), due(task))),
    !task.closed && task.blocked && blockedCard(task),
    fields([[tr('下一步','Next'),queueStep(task,tr,clock)], [w.goal, task.goal], [w.outcome, taskSummary(task)]]),
    el('section', {}, el('h2', {}, w.acceptance),
      pending && (loaded?.problem || loaded?.text !== undefined ? button('check-again', w.refresh, () => loadHandoff(task.id)) :
        el('p', { class: 'dim' }, tr('正在核对这项任务的代码状态…', 'Checking this task’s working tree…'))),
      own.length > 0 && list(own),
      generic.length > 0 && el('details', { 'data-key': 'standard', open: generic.some(isOpen) }, el('summary', {}, `${w.standard} · ${passed}/${generic.length}`), list(generic))),
    el('section', {}, el('h2', {}, w.handoff), handoffBox(task.id)),
    fields([[w.folder, task.root], [w.branch, task.branch], [w.task, el('span', { class: 'id' }, task.id)]]),
  ]
}

function trouble() {
  const w = words()
  const { kind, text } = state.problem
  if (panel) {
    const install = kind === 'missing' || kind === 'old'
    const heading = {
      missing: tr('先安装 Harness CLI','Install Harness CLI first'),
      old: tr('请更新 Harness CLI','Update Harness CLI'),
    }[kind] ?? tr('无法读取工作区','Could not load workspace')
    const how = {
      host: tr('请在 Orca 中打开 Harness 面板。','Open the Harness panel in Orca.'),
      workspace: tr('请先在 Orca 中打开工作区，然后刷新。','Open a workspace in Orca, then refresh.'),
      missing: tr('在本机工作区打开 Harness Tools，选择 Install workbench CLI。安装后回到这里刷新。',
        'In a local workspace, open Harness Tools and choose Install workbench CLI. Then refresh this panel.'),
      old: tr('请在本机工作区打开 Harness Tools，选择 Install workbench CLI，再回到这里刷新。','In a local workspace, open Harness Tools and choose Install workbench CLI. Then refresh.'),
    }[kind] ?? tr('请在 Harness Tools 检查 CLI 安装后重试。','Check the CLI installation in Harness Tools and try again.')
    return el('article', { class:'card', role:'alert' },
      el('h3', {}, heading),
      el('p', {}, how),
      !install && text && !['host','workspace'].includes(kind) && el('details', {}, el('summary', {}, tr('技术详情','Technical details')), el('pre', {}, text)))
  }
  if (!onPhone && /board did not answer/.test(text)) return el('article', { class: 'card bad', role: 'alert' },
    el('h3', {}, tr('本机任务读取超时', 'Local tasks took too long to load')),
    el('p', {}, state.board ? w.stale : tr('尚未取得任务列表。请重试，或先查看示例。', 'No task list received. Retry or explore the example.')),
    el('footer', {}, button('retry', tr('重新读取', 'Retry'), refresh, { disabled: refreshing }), button('try-demo', w.example, example)),
    el('details', {}, el('summary', {}, tr('技术详情', 'Technical details')), el('pre', {}, text)))
  if (kind === 'unpaired') return pairForm()
  const fix = { away: [w.away, w.awayHow], missing: [w.missing, w.missingHow, INSTALL], old: [w.old, w.oldHow, INSTALL] }[kind]
  return el('article', { class: 'card bad', role: 'alert' },
    el('h3', {}, fix?.[0] ?? w.failed),
    fix ? [el('p', {}, fix[1]), fix[2] && el('pre', { tabindex: '0' }, fix[2]), text && el('p', { class: 'dim' }, text)] : el('pre', { tabindex: '0' }, text),
    state.board && el('p', { class: 'dim' }, w.stale))
}

function pairForm() {
  const w = words()
  const field = (name, more) => el('input', {
    type: 'text', 'data-key': `pair-${name}`, value: state.pairing[name], autocomplete: 'off', spellcheck: 'false',
    placeholder: w.pairing[name], 'aria-label': w.pairing[name], oninput: event => { state.pairing[name] = event.target.value }, ...more,
  })
  return el('article', { class: 'card' },
    el('h3', {}, w.pairing.title), el('p', {}, w.pairing.how),
    el('footer', {}, button('scan', w.pairing.scan, () => join('scan'), { class: 'yes', disabled: state.busy })),
    el('details', { 'data-key': 'by-hand' }, el('summary', {}, w.pairing.byHand),
      el('footer', { class: 'stack' }, field('address', { inputmode: 'url' }), field('code', { autocapitalize: 'characters' }),
        button('pair', w.pairing.join, () => join('pair'), { disabled: state.busy }))))
}

function picture(rows) {
  const make = (name, given) => {
    const node = document.createElementNS('http://www.w3.org/2000/svg', name)
    for (const [key, value] of Object.entries(given)) node.setAttribute(key, value)
    return node
  }
  // Four dots of white on every side belong to the code.
  const svg = make('svg', { viewBox: `-4 -4 ${rows.length + 8} ${rows.length + 8}`, class: 'qr', role: 'img', 'aria-label': words().phones.picture })
  svg.append(make('path', { d: rows.flatMap((row, y) => [...row].map((dot, x) => (dot === '1' ? `M${x} ${y}h1v1h-1z` : ''))).join('') }))
  return svg
}

function phonesPage() {
  const w = words()
  const { phones: list, pairing, trouble: wrongWith } = state.phones ?? { phones: [] }
  return [
    el('h1', {}, w.phones.title), el('p', { class: 'lead' }, w.phones.how),
    wrongWith && el('p', { class: 'bad' }, wrongWith),
    pairing
      ? el('article', { class: 'card' }, picture(pairing.qr), el('p', {}, w.phones.scan),
          fields([[w.pairing.address, el('code', {}, pairing.address)], [w.pairing.code, el('code', {}, pairing.code)]]),
          el('footer', {}, el('span', { class: 'id' }, w.phones.lasts), button('stop', w.phones.stop, () => phones('phone_stop'))))
      : el('p', {}, button('pair', w.phones.pair, () => phones('phone_pair'), { class: 'yes' })),
    el('section', {}, el('h2', {}, w.phones.paired), list.length === 0
      ? el('p', { class: 'dim' }, w.phones.none)
      : list.map(one => el('article', { class: 'card' }, el('h3', {}, one.name || one.id),
          el('footer', {}, el('span', { class: 'id' }, clock(new Date(one.added * 1000).toISOString())), button(`remove-${one.id}`, w.phones.remove, () => phones('phone_remove', { id: one.id })))))),
  ]
}

function guide() {
  const w = words()
  const step = to => {
    forget()
    state.frame = to
    if (!onPhone) { resetDesk(); state.page = null }
    else if (state.page) loadHandoff(state.page)
    draw()
  }
  if (!onPhone) return el('aside',{class:'walkthrough'},
    el('div',{},txt([icon('demo',15),tr('示例','Example')],'example-label'),
      state.demo.frames.map((one, index) => button('frame-' + one.name,w.frames[one.name][0],()=>step(index),{'aria-current':index===state.frame?'step':undefined})),
      state.frame + 1 < state.demo.frames.length && button('next',[w.next,icon('right',13)],()=>step(state.frame+1))),
    el('p',{},w.frames[frame().name][1]))
  return el('aside', { class: 'card' },
    el('nav', {}, state.demo.frames.map((one, index) =>
      button(`frame-${one.name}`, w.frames[one.name][0], () => step(index), { 'aria-current': index === state.frame ? 'step' : undefined }))),
    el('p', {}, w.frames[frame().name][1]), el('p', { class: 'dim' }, w.demo),
    state.frame + 1 < state.demo.frames.length && button('next', w.next, () => step(state.frame + 1)))
}

function go(id) {
  state.page = id
  draw()
  if (id === PHONES) phones()
  else if (id) loadHandoff(id)
  say('')
  document.getElementById('view').focus({ preventScroll: true })
  window.scrollTo(0, 0)
}

const exampleButton = () => !state.demo && button('example', words().example, example)
const languageButton = () => button('language', words().language, switchLanguage)

/** What a narrow bar has no room for. */
const phoneMenu = () => onPhone && !state.page && el('nav', { class: 'last' }, exampleButton(), languageButton(),
  !state.demo && board() && state.problem?.kind !== 'unpaired' && button('leave-computer', words().leaveComputer, leave))

const tr = (zh, en) => state.lang === 'zh' ? zh : en
let refreshing = false
let slow = false
let section = panel ? 'home' : 'waiting', project = '', query = '', order = 'default'
let selected = '', tab = 'checks', expanded = false, drawer = false, narrowDetail = false
let visible = [], pendingRead, composing = false
const narrow = matchMedia('(max-width: 810px)')
const small = matchMedia('(max-width: 995px)')
const txt = (value, cls = '') => el('span', { class: cls }, value)
const cut = value => el('span', { class: 'cut', title: value }, value)
const tool = (key, glyph, label, action, props = {}) => button(key, icon(glyph), action, { class: 'tool', title: label, 'aria-label': label, ...props })
const captions = () => ({
  home: tr('首页','Home'), governance: tr('任务治理','Task governance'),
  bulletins:tr('黑板','Blackboard'), initiative:tr('项目','Projects'), shared:tr('团队协作','Shared work'), team: tr('团队设置','Team settings'), impact: tr('效能复盘','Impact'), all: tr('进展', 'Progress'), waiting: tr('工作台', 'Workbench'), open: tr('进行中', 'In progress'),
  closed: tr('最近结束', 'Recently closed'), asks: tr('等待回复', 'Waiting on others'), project,
  blocked: tr('受阻任务', 'Blocked'), request: tr('审批请求', 'Approvals'), ask: tr('等待回复', 'Waiting on others'),
})
const reports = new Map()
let impact, period = 7
let raw=false, teamFilter=''
let showResults=false
let picked = new Map(), onlyLate = false, batch = null
function resetDesk() {
  raw=false; teamFilter=''
  governance?.cancel()
  review?.reset()
  picked.clear()
  onlyLate = false
  showResults = false
  section = 'all'; project = ''; query = ''; order = 'default'
  selected = ''; tab = 'checks'; expanded = drawer = narrowDetail = false
}
function select(name, folder = '') {
  resetDesk()
  section = name
  project = folder
  state.page = null
  if (!state.demo) collaboration?.reload()
  if (name === 'impact') return loadImpact(period)
  if (name === 'governance') return openGovernance()
  draw()
}
function choose(key, reveal = true) {
  showResults=false
  const entry=visible.find(row=>row.key===key)
  if (entry && !state.demo && !onPhone && ['open','blocked','shared'].includes(entry.kind)) review.memory().read(entry)
  selected = key
  narrowDetail = true
  drawer = false
  tab = 'checks'
  state.page = null
  draw()
  if (reveal) document.querySelector('.ticket[aria-current]')?.scrollIntoView({ block: 'nearest' })
}
const syncTime = () => tr('已同步 ', 'Synced ') + new Date(state.readAt).toLocaleTimeString(state.lang, { hour:'2-digit', minute:'2-digit', hour12:false })
// Enrollment is a deliberate, local action. No store lookup, prompt or CLI
// invocation on page load, including for users who chose local-only mode.
function statistics(data) {
  if (!tauri || onPhone || state.demo || state.problem || !data) return
  const projects = new Map()
  if (!panel) for (const task of data.open) {
    if (task.root && !projects.has(task.root)) projects.set(task.root, task.id)
  }
  if (!panel && !projects.size) return
  const selectProject = !panel && el('select', {'aria-label':tr('项目目录','Project folder')},
    projects.size > 1 && el('option', {value:'',disabled:true,selected:true},tr('选择项目','Choose project')),
    [...projects].map(([root]) => el('option', {value:root},root)))
  const share = (scope, label) => button('share-'+scope,label,async event => {
      const control = event.currentTarget
      const root = selectProject && selectProject.value
      if (!panel && !projects.has(root)) {
        say(tr('请先选择项目。','Choose a project first.'), 'error')
        return
      }
      control.disabled = true
      try {
        await tauri.core.invoke('enable_org_statistics', panel ? {scope} : {id:projects.get(root),root,scope})
        say(tr('请在终端查看实际生效范围。','Check the terminal for the effective selection.'))
      } catch (error) { say(wrong(error), 'error') }
      finally { control.disabled = false }
    })
  return el('details', {'data-key':'org-sharing',class:'org-sharing'},
    el('summary', {}, tr('统计共享设置','Share statistics')),
    selectProject,
    el('p', {}, tr('组织项目共享全部允许类别的汇总统计。首次加入请在终端核对接收地址。',
      'Share all permitted aggregate categories. Check the recipient in the terminal on first use.')),
    share('organization',tr('开启全部组织统计','Share all with organization')),
    el('p', {}, tr('个人项目仅共享当前仓库的汇总统计。请在终端确认接收方。',
      'Personal project? Share only this checkout’s aggregates. Confirm the recipient in the terminal.')),
    share('community',tr('分享给 Harness 社区','Share with Harness community')),
    share('project',tr('选择已连接的团队','Choose a connected team')))
}

function sidebar(data) {
  const c = captions()
  const navigate = (key, glyph, amount) => button('nav-' + key,
    [icon(glyph), cut(c[key]), amount > 0 && txt(amount, 'num')], () => {select(key); usage.count('section',true)},
    { 'aria-current': (section === key || (!state.demo && key==='all' && ['blocked','asks','closed'].includes(section) && !project)) && state.page !== PHONES ? 'page' : undefined })
  const projects = new Map()
  const listingProjects = !state.demo && section==='all' && !raw && !teamFilter && !query &&
    visible.length && visible.every(r=>r.kind==='initiative')
  const shortcuts = listingProjects ? [] : state.demo ? queue(data,'all','','','default') : desktopRows('tracking')
  for (const row of shortcuts) {
    const name=state.demo ? row.name : attention.pathOf(row)[0]
    if (name) projects.set(name, (projects.get(name) || 0) + 1)
  }
  const name = data?.engineer.name || tr('本机', 'Local')
  const status = state.demo ? tr('示例模式', 'Example') : state.problem ? tr('读取失败', 'Read failed') :
    !data ? tr('正在读取', 'Reading') : syncTime()
  return [
    el('div', { class: 'brand' }, el('img', { src:'mark.svg', width:32, height:32, alt:'' }), 'Harness',
      small.matches && tool('close-menu','close',tr('收起导航','Close navigation'), () => { drawer = false; draw() })),
    el('div', { class:'side-scroll' },
      el('nav', {}, state.demo ? [
        navigate('all','layers'), navigate('waiting','inbox',data && waiting(data)),
        navigate('open','circle'), navigate('asks','ask',data?.asks.length), navigate('closed','done')
      ] : [
        panel && navigate('home','layers'),
        navigate('waiting','inbox',data && desktopRows('attention').length),
        navigate('all','layers'), tauri && navigate('bulletins','list'), tauri && navigate('team','team'), tauri && navigate('impact','chart'),
        tauri && navigate('governance','history')
      ]),
      statistics(data),
      projects.size > 0 && el('section', { class:'projects' }, el('h2', {},tr('项目','Projects')),
        [...projects].sort((a,b) => b[1]-a[1]).map(([name, total]) =>
          button('project-' + name, [txt('', 'dot tone-' + [...name].reduce((n,ch) => (n*31+ch.codePointAt(0))%6, 0)),cut(name),txt(total,'num')],
            () => select('project', name), { 'aria-current': project === name && state.page !== PHONES ? 'page' : undefined })))),
    el('div', { class:'side-end' },
      state.demo ? tauri && button('leave',[icon('back'),words().leave], () => { state.demo = null; forget(); select('waiting') }) :
        [!panel && button('example',[icon('demo'),words().example],example),
         tauri && !panel && button('phones',[icon('phone'),words().phones.title], () => { drawer = false; expanded = false; go(PHONES) },
           { 'aria-current': state.page === PHONES ? 'page' : undefined })],
      button('language',[icon('language'), words().language],switchLanguage)),
    el('div', { class:'identity' }, txt([...name][0].toUpperCase(), 'avatar'),
      el('div', {}, cut(name), el('small', { class:state.problem && !state.demo ? 'bad' : '' },status))),
  ]
}
function statusOf(row) {
  if (row.kind !== 'open') return row.kind
  return ['queued','paused','stalled'].includes(row.state) ? row.state : 'open'
}
function blocker(row) {
  if (row.kind !== 'blocked') return
  return ({
    approval:tr('待审批','Review needed'), waiting:tr('等待回复','Waiting for reply'),
    missing:tr('找不到项目目录','Folder missing'), human:tr('需要你确认','Needs your input'),
    check:tr('可交给 Agent 核实','Agent can check'),
  })[row.next_action] || tr('受阻','Blocked')
}
function statusIcon(row) {
  const name = statusOf(row)
  const obstacle = {waiting:'circle',missing:'folder',check:'sync',human:'ask',approval:'shield'}
  const shape = { initiative:'folder', shared:'team', request:'shield', blocked:obstacle[row.next_action] || 'flag', paused:'blocked', stalled:'flag', queued:'circle', ask:'ask', closed:row.state === 'integrated' ? 'branch' : row.state === 'cancelled' ? 'stop' : 'done' }[name]
  return txt(shape ? icon(shape,16) : el('i'), 'status ' + name)
}
function dateLabel(iso, time = false) {
  return iso && new Date(iso).toLocaleString(state.lang, { month:'short',day:'numeric', ...(time && {hour:'2-digit',minute:'2-digit',hour12:false}) })
}
// Keep the default project list about outcomes. Status, ownership and
// execution are alternate views of this same list, never stacked filters.
function progressView() {
  const view = teamFilter || (raw ? 'raw' : section === 'project' ? 'all' : section)
  const choices = [
    ['all',tr('按项目','Projects')],
    ...(!project && collaboration?.joined() ? [
      ['mine',tr('我负责','Owned')],['involved',tr('我参与','Involved')],['claim',tr('待认领','Unclaimed')]
    ] : []),
    ['blocked',tr('受阻','Blocked')],['asks',tr('等回复','Waiting')],['closed',tr('已结束','Closed')],
    ['raw',tr('展开分支','Show branches')]
  ]
  function switchView(event) {
    const value = event.target.value
    const text = query, sort = order, folder = project
    resetDesk()
    query = text
    order = sort
    project = folder
    section = ['blocked','asks','closed'].includes(value) ? value : folder ? 'project' : 'all'
    raw = value === 'raw'
    if (['mine','involved','claim'].includes(value)) teamFilter = value
    draw()
  }
  return el('select',{'data-key':'progress-view',class:'progress-view','aria-label':tr('进展视图','Progress view'),onchange:switchView},
    choices.map(([value,label])=>el('option',{value,selected:value===view},label)))
}
function queueItem(row) {
  const name = row.title || row.what
  if (row.kind==='initiative') {
    const lead = row.lead
    const note = dot(queueStep(lead,tr,clock),attention.conclusion(lead))
    return button('row-'+row.key, el('div',{class:'summary'},
      el('div',{class:'subject',title:name},name),
      note && el('div',{class:'minor'},cut(note))),
      ()=>choose(row.key,false),{class:'ticket project-brief','aria-current':selected===row.key?'true':undefined})
  }
  const deadline = attention.due(row)
  const late = !row.closed && deadline && minutesBetween(now(),deadline)<0
  const priority = row.priority
  const reason = section !== 'blocked' && blocker(row)
  const hint = section === 'blocked' ? blocker(row) : queueStep(row,tr,clock)
  const date = order === 'recent' ? row.closed || row.updated || row.created : row.closed || deadline
  const glyph = date && date === deadline
  return button('row-' + row.key, [
    statusIcon(row),
    el('div', { class:'summary' },
      el('div', { class:'subject', title:name },name),
      el('div', { class:'minor' },
        row.state === 'integrated' ? txt(tr('已合并','Merged')) : priority && txt(priority,'rank ' + priority),
        reason ? cut(reason) : row.name && cut(row.name),
        row.kind==='initiative' && txt(row.items.length+' '+tr('项','items')),
        row.steps?.length>0 && txt('+'+row.steps.length),
        date && txt([glyph && icon('calendar',12), dateLabel(date)], late && glyph ? 'when bad' : 'when')),
      hint && el('div',{class:'next-hint'},hint)),
  ], () => {choose(row.key, false); usage.count('select',true,row.root)}, { class:'ticket', 'aria-current': selected === row.key ? 'true' : undefined })
}
function blockTools() {
  const eligible = selectableBlocks(visible)
  const all = eligible.length > 0 && picked.size === eligible.length
  return el('div',{class:'blocktools'},
    el('label',{},el('input',{type:'checkbox',checked:all,'data-key':'pick-all',
      disabled:!eligible.length || !!state.problem || !!batch?.running,
      onchange:()=>{picked = new Map(all ? [] : eligible.map(t=>[t.id,t.block_revision]));draw()}}),
      tr('全选当前列表','Select visible')),
    button('only-late',tr('仅逾期','Overdue'),()=>{onlyLate=!onlyLate;draw()},
      {'aria-pressed':String(onlyLate),disabled:!!batch?.running}))
}
function stepText(task,status=task.next_action) {
  const need = (task.blocked || task.previous_block)?.need
  const ask = board()?.asks.find(a=>a.task===task.id)
  const request = board()?.requests.find(r=>r.task===task.id)
  return ({
    check:tr('Agent 会先核实原因。只有确认可以继续，才会做下一步。','The agent checks the obstacle before doing the next step.'),
    missing:tr('找不到原来的项目文件夹。请先恢复文件夹，或确认这件事是否已经完成。','Restore the missing project folder or check whether the work is already finished.'),
    waiting:ask ? tr('还在等 '+ask.who+' 回复。','Waiting for '+ask.who+'. ')+ask.what :
      tr('还没有收到有效答复。','No confirmed answer yet. ')+(need||''),
    approval:tr('请先决定是否允许这项操作。','Review this request first. ')+(request?.what||''),
    human:need||tr('需要你先确认原来的问题。','Please review the original question.'),
    busy:tr('同一文件夹还有别的任务在做。等它结束后再试。','Try again when the other work in this folder finishes.'),
    project:tr('无法确认这是原来的项目。请核对项目文件夹。','Check that the original project folder is available.'),
    branch:tr('当前分支已变化。请先切回任务原来的分支。','Switch back to the original branch before continuing.'),
    runner:tr('找不到配置的 Agent。请检查本机的 Agent 安装。','Check the installation of your configured agent.'),
    timeout:tr('Agent 用完了 10 分钟。重试前请先查看已有改动。','The agent reached 10 minutes. Review changes before retrying.'),
    failed:tr('Agent 没有正常结束。请先检查运行记录。','The agent stopped unexpectedly. Review its run before retrying.'),
    changed:tr('任务在处理期间发生了变化。请核对最新进度。','The task changed during the run. Review its current state.'),
    progress:tr('Agent 报告已完成下一步，请核对改动。','The agent reports progress. Review its changes.'),
    review:tr('Agent 未确认问题已经解决，保留原状。','The agent could not confirm progress. No status change.'),
    error:tr('未能确认结果。请刷新并查看任务记录。','Refresh and review the task before retrying.'),
    running:tr('正在检查能否继续…','Checking whether work can continue…'),
    planned:tr('等待检查','Waiting to check'),
  })[status] || need || tr('请先刷新任务','Refresh first')
}
function receipt(task,r) {
  const link = r.status==='approval' && board()?.requests.find(o=>o.task===task.id)
  return el('div',{class:'outcome'},
    r.pr && el('strong',{},r.pr.repo+' #'+r.pr.number+' · '+({
      MERGED:tr('已合并。无需再催合并，请核对剩余验收。','Merged. Review remaining checks.'),
      CLOSED:tr('已关闭，未合并。请确认是否还要继续。','Closed without merging. Check whether to proceed.'),
      OPEN:tr('仍未合并。','Still open.')
    })[r.pr.state]),
    r.unverified && el('p',{},tr('未能核实 GitHub 状态，请手动查看。','Could not verify the PR. Check GitHub.')),
    !(r.pr?.state==='MERGED' && r.status==='waiting') && el('div',{},stepText(task,r.status)),
    r.open && r.open.toLowerCase()!=='none' && el('p',{},r.open),
    r.changed && r.changed.toLowerCase()!=='none' && el('p',{},tr('本次改动 · ','Changes · '),r.changed),
    r.proof && r.proof.toLowerCase()!=='none' && el('p',{},tr('验证 · ','Verification · '),r.proof),
    link && button('review-'+link.id,tr('查看审批','Review request'),()=>{select('waiting');choose('request:'+link.id)}),
    (r.evidence || r.error) && el('details',{'data-key':'log-'+task.id},el('summary',{},tr('运行记录','Run details')),r.error||r.evidence))
}
function resultPane() {
  return el('section',{class:'inspector'},
    el('div',{class:'actions'},tool('back','back',words().back,backToList),el('strong',{},tr('处理结果','Results'))),
    el('div',{class:'paper','data-row':'outcomes'},el('div',{class:'sheet'},
      el('h1',{},batch.running ? tr('正在逐项检查','Checking selected tasks') : tr('接下来需要做什么','What happens next')),
      batch.items.map(({task,result})=>el('article',{class:'run-row'},
        el('h3',{},task.title),receipt(task,result))))))
}
function blockFooter() {
  const rows = selectableBlocks(visible,picked)
  const n = rows.length
  const eligible = rows.filter(t=>t.next_action==='check').length
  return el('footer',{class:'batchbar'},
    batch && button('outcomes',batch.running ? tr('查看进度','View progress') : tr('查看处理结果','View results'),()=>{
      showResults=true; narrowDetail=true; draw()
    },{class:'results-link'}),
    !batch?.running && el('div',{},!n ? tr('勾选想继续的任务。仍需帮助的会告诉你原因。','Choose tasks to continue. See what still needs you.') :
      eligible ? tr(eligible+' 项会交给 Agent 核实，能继续就做下一步。每项最多 10 分钟，会消耗 Token。','The agent can check and work on '+eligible+' tasks. Up to 10 minutes each. Uses tokens.') :
      tr('这些任务还缺少必要条件。查看你需要做什么，不会启动 Agent。','See what is missing. No agent will start.')),
    rows.some(t=>pullNumber(t)) && el('div',{},tr('会用本机 gh 查询相关 GitHub 合并记录。','Uses local gh to check GitHub merge status.')),
    el('div',{class:'batchactions'},
      tool('refresh','sync',words().refresh,refresh,{disabled:refreshing || !!batch?.running}),
      button('continue',batch?.running ? tr('正在处理 ','Working ')+batch.done+'/'+batch.items.length :
        (n&&!eligible ? tr('检查原因','Check blockers') : tr('检查并继续','Check and continue'))+' ('+n+')',continueSelected,
        {class:'primary',disabled:!n || refreshing || !!state.problem || !!batch?.running})))
}
async function continueSelected(one) {
  const direct=!!one?.previous_block && one?.block_revision && one.key===selected && !one.closed
  if (state.demo || onPhone || !tauri || state.problem || refreshing || batch?.running || (!direct && section !== 'blocked')) return
  const rows = direct?[one].filter(canRunNext):selectableBlocks(visible,picked)
  if (!rows.length) return
  const run = batch = {running:true,done:0,items:rows.map(task=>({task,result:{status:task.next_action==='check'?'planned':task.next_action}}))}
  picked.clear()
  showResults=narrowDetail=true
  draw()
  for (const item of run.items) {
    const t=item.task
    const number=pullNumber(t)
    let pr
    if (number) {
      item.result={status:'running'}
      draw()
      try { pr=await tauri.core.invoke('check_merge',{id:t.id,revision:t.block_revision,number}) } catch {}
      item.result={status:t.next_action}
    }
    if(t.next_action==='check') {
      item.result={status:'running'}
      draw()
      try {
        if (state.problem) throw Error(words().stale)
        item.result=await perform('continue_task',{id:t.id,revision:t.block_revision})
      } catch (error) { item.result={status:'error',error:wrong(error)} }
    }
    if(number) Object.assign(item.result,{pr,unverified:!pr})
    run.done++
    draw()
  }
  if (rows.some(t=>t.next_action==='check')) await refresh()
  run.running=false
  draw()
}
function queuePane() {
  const c = captions()
  let group
  const items = visible.map(row => {
    const heading = order === 'default' && group !== row.kind && (state.demo ? ['all','project','waiting'].includes(section) : section==='waiting')
    group = row.kind
    if (section !== 'blocked') return [heading && el('h3', {}, section==='waiting' && !state.demo && row.kind==='open' ? tr('我的下一步','My next steps') : c[row.kind]), queueItem(row)]
    const checked = picked.get(row.id) === row.block_revision && !!row.block_revision
    return el('div',{class:'checkrow'},
      el('input',{type:'checkbox','data-key':'pick-'+row.id,'aria-label':row.title,checked,
        disabled:!!state.problem || !!batch?.running || !row.block_revision,
        onchange:event=>{
          if (event.target.checked) picked.set(row.id,row.block_revision)
          else picked.delete(row.id)
          draw()
        }}),queueItem(row))
  })
  const placeholder = tr('搜索任务、项目、编号','Search tasks, projects, IDs')
  const progress = !state.demo && ['all','project','blocked','asks','closed'].includes(section)
  const sort = tr('排序','Sort')
  const clear = () => { query = ''; selected = ''; draw(); document.querySelector('#lookup')?.focus() }
  return el('section', { class:'queue' },
    el('div', { class:'qhead' },
      small.matches && tool('menu','menu',tr('导航','Navigation'),() => { drawer = true; draw() }),
      el('h1', { title:c[section] },progress ? project.split(' / ').at(-1) || c.all : c[section]), !progress && txt(visible.length,'amount'),
      collaboration && !state.demo && button('capture',tr('＋ 记一件事','＋ Capture'),collaboration.capture(project),{class:'quick-add',disabled:!!state.problem}),
      el('label', { class:'sort ' + (order === 'default' ? '' : 'ordered'), title:sort }, icon('filter',17),
        el('select', { 'aria-label':sort, 'data-key':'sort', onchange:event => { order = event.target.value; draw() } },
          [['default',progress?tr('默认顺序','Default'):tr('按状态分组','Group by status')],['recent',tr('最近更新','Recently updated')],['due',tr('截止时间优先','Earliest deadline')]].map(([value,label]) =>
            el('option', { value, selected:value===order },label))))),
    el('div', { class:'lookup' },icon('search',16),
      el('input', { id:'lookup', 'data-key':'search', value:query, placeholder, 'aria-label':placeholder,
        oncompositionstart:() => { composing = true },
        oncompositionend:event => { composing = false; search(event.target.value) },
        oninput:event => { if (!event.isComposing && !composing) search(event.target.value) } }),
      query ? tool('clear','close',tr('清空搜索','Clear search'),clear) : !progress && el('kbd', {}, '⌘ K'),
      progress && progressView()),
    section === 'blocked' && blockTools(),
    el('div', { class:'feed', 'data-scope':JSON.stringify([section, project, query, order]) },
      !state.demo && collaboration?.warning(),
      items.length ? items : el('div',{class:'no-results'},icon(query ? 'search' : 'inbox',26),
        el('strong',{}, query ? tr('没有匹配的事项','No results') : tr('这里暂时没有事项','Nothing here yet')),
        !state.demo && !query && section==='waiting' && [
          el('p',{},tr('需要你决定或接手时会出现在这里。','Decisions and handoffs will appear here.')),
          button('view-projects',tr('查看进展','See progress'),()=>select('all'))],
        query && button('clear-empty',tr('清空搜索','Clear search'),clear))),
    section === 'blocked' ? blockFooter() : el('div', {class:'qfoot'},el('kbd',{},'↑'),el('kbd',{},'↓'),tr('切换','Move'),el('kbd',{},'↵'),tr('专注阅读','Focus'),
      !state.demo && tauri && tool('refresh','sync',words().refresh,refresh,{disabled:refreshing})))
}
function search(value) {
  if (value === query) return
  query = value
  selected = ''
  tab = 'checks'
  draw()
}
function parts(label, glyph, value) {
  return value && el('div',{class:'prop'},icon(glyph,15),txt(label),el('div',{title:typeof value === 'string' ? value : undefined},value))
}
/** The task with the acceptance read for it. While it is read again, the last one stays on screen. */
function inspected(task) {
  if (task.acceptance.tree !== 'deferred') return task
  const got = state.handoffs[task.id]
  return got?.acceptance ? { ...task, acceptance:got.acceptance, rereading:Boolean(got.reading), refreshFailed:Boolean(got.problem) } : task
}
function acceptance(task) {
  const w = words()
  const got = state.handoffs[task.id]
  task = inspected(task)
  const { items, tree } = task.acceptance
  if (tree === 'deferred' && state.problem && !state.demo && !got) return el('p',{class:'bad'},tr('刷新成功后可查看验收结果','Refresh to load checks'))
  if (tree === 'deferred') return got?.problem || got?.text !== undefined ?
    el('div',{class:'issue'},el('p',{},got.problem || tr('没有取得验收记录','No checks received')),
      button('retry-check',tr('重试','Retry'),() => loadHandoff(task.id))) :
    el('div',{class:'pending'},txt('','spinner'),tr('正在核对工作区…','Checking working tree…'))
  const own = sorted(items.filter(item => item.source !== 'generic' && item.source !== 'project'))
  const generic = items.filter(item => item.source === 'generic' || item.source === 'project')
  const row = (item,label) => itemRow(item,tree,task.root,accepting?.item(task,item),label,task.id)
  const list = entries => el('ul',{class:'items'},entries.map(item => row(item)))
  const names = {
    verify:tr('项目验证','Project verification'), committed:tr('改动已提交','Committed changes'),
    pushed:tr('远程分支包含当前提交','Remote branch contains commit'), untouched:tr('未改动的仓库','Unchanged repositories'),
  }
  const summary = n => n ? txt(tr(' · '+n+' 项未通过',' · '+n+' failed'),'bad') : null
  const groupStatus = group => {
    if (group.failed) return summary(group.failed)
    const statuses = new Set(group.rows.map(({item})=>verdict(item,tree)))
    if (statuses.size===1) return txt(' · '+w.verdict[[...statuses][0]],'dim')
  }
  const standards = () => el('ul',{class:'items'},repositoryChecks(generic).map(group=>{
    if (group.item) return row(group.item)
    return el('li',{class:'repo-rule'},el('details',{'data-key':'repos-'+group.rule},
      el('summary',{},names[group.rule],tr(' · '+group.rows.length+' 个仓库',' · '+group.rows.length+' repositories'),groupStatus(group)),
      el('ul',{class:'items'},group.rows.map(({item,path})=>row(item,path || tr('主仓库','Root repository'))))))
  }))
  const progress = entries => {
    const total=entries.filter(i=>i.status!=='skip').length
    const passed=entries.filter(i=>verdict(i,tree)==='pass').length
    const stale=entries.filter(i=>verdict(i,tree)==='stale').length
    return {passed,total,stale}
  }
  const {passed,total,stale} = progress(own.length ? own : generic)
  const standard = progress(generic)
  const failed = generic.filter(i=>verdict(i,tree)==='fail').length
  const groupTitle=generic.some(i=>i.source==='project') ? tr('项目与通用检查','Project and standard checks') : w.standard
  const title = own.length ? tr('任务验收','Task checks') : groupTitle
  return [
    got?.problem && el('p',{class:'revision-hint',role:'alert'},tr('更新失败，保留上次记录。','Refresh failed. Showing the last record.'),
      button('retry-check',tr('重试','Retry'),() => loadHandoff(task.id))),
    total > 0 && el('div',{class:'ratio'},
      el('div',{},el('strong',{},title),txt(stale===total
        ? tr(total+' 项需复核',total+' to recheck') : passed + ' / ' + total)),
      el('progress',{value:passed,max:total,'aria-label':title})),
    task.state !== 'integrated' && ['changed','unknown'].includes(tree) &&
      el('p',{class:'revision-hint'},w.standing[tree](),tree==='changed' &&
        tr('。先运行检查，再复核需要人工判断的项。','. Run checks, then review manual items.')),
    !items.length && el('p',{class:'dim'},task.state === 'integrated' ? tr('没有本地验收记录','No local checks recorded') : tr('还没有验收项','No checks recorded')),
    own.length > 0 && list(own),
    generic.length>0 && (own.length ? el('details',{'data-key':'standard',class:'standard-checks'},
      el('summary',{},groupTitle,' · ',standard.total, tr(' 项',' checks'),summary(failed)),standards()) : standards()),
  ]
}
function taskSummary(task) {
  if (!task.summary || task.state !== 'integrated') return task.summary
  return el('details',{'data-key':'github-history'},el('summary',{},tr('查看 GitHub 记录','GitHub record')),task.summary)
}
function taskBody(task) {
  const w = words()
  const blocked = !task.closed && (task.blocked || task.previous_block)
  const isLate = task.deadline && !task.closed && minutesBetween(now(),task.deadline) < 0
  return [
    task.state === 'integrated' && el('p',{class:'goal'},w.standing.integrated()),
    !task.closed && task.previous_block && el('p',{class:'dim'},tr('以下是上次记录的问题，当前进展待核实。','The last issue may need a fresh check.')),
    !task.closed && canRunNext(task) && task.previous_block && task.block_revision && !state.demo && button('check-again',
      task.next_action==='check'?tr('检查并继续','Check and continue'):tr('检查原因','Check blockers'),
      ()=>continueSelected(task),{disabled:refreshing||!!state.problem||!!batch?.running}),
    !task.closed && task.next_action && (task.next_action!=='check' || canRunNext(task)) &&
      !(task.next_action==='human' && blocked?.need) && receipt(task,{status:task.next_action}),
    task.last_attempt && el('details',{'data-key':'last-run'},el('summary',{},tr('上次处理结果','Previous result'),' · ',clock(task.last_attempt.at)),receipt(task,task.last_attempt)),
    blocked && el('section',{class:'decision-note'},
      task.next_action!=='approval' && blocked.need && el('p',{},el('strong',{},w.needs),'　',blocked.need),
      (blocked.reason || blocked.recommend) && el('details',{'data-key':'block-context',open:!blocked.need},
        el('summary',{},tr('上次受阻原因与建议','Previous blocker and recommendation')),
        fields([[w.reason,blocked.reason],[w.recommends,blocked.recommend]]))),
    !state.demo && collaboration?.controls(task,state.handoffs[task.id]),
    task.state==='integrated' ? taskSummary(task) :
      (task.goal || task.summary) && el('details',{'data-key':'task-goal'},
        el('summary',{},tr('目标与说明','Goal and context')),
        [...new Set([task.goal,task.summary].filter(Boolean))].map(value=>el('p',{class:'goal'},value))),
    el('details',{'data-key':'workspace-details',open:!!state.demo},
      el('summary',{},tr('执行环境与优先级','Execution and priority')),
      !state.demo && !state.problem && orca?.controls(task),
      el('div',{class:'properties'},
      parts(tr('工作目录','Workspace'),'folder',task.root && el('details',{'data-key':'path'},el('summary',{},task.workspace || task.root),el('code',{},task.root))),
      parts(w.branch,'branch',task.branch && el('code',{},task.branch)),
      parts(tr('优先级','Priority'),'flag',task.priority && txt(task.priority,'rank ' + task.priority)),
      parts(task.closed ? tr('结束时间','Closed') : tr('截止时间','Deadline'),'calendar',
        (task.closed || task.deadline) && txt(dateLabel(task.closed || task.deadline,true) + (isLate ? tr(' · 已逾期',' · Overdue') : ''),isLate ? 'bad' : '')),
      parts(tr('更新于','Updated'),'history',dateLabel(task.updated,true)))),
    el('nav',{class:'switcher'},[['checks','list',tr('验收清单','Checks')],['notes','history',tr('交接记录','Handoff')]].map(([key,symbol,label]) =>
      button('tab-'+key,[icon(symbol,16),label],()=>{if(!state.demo && tab!==key && key==='checks') review.memory().ask(task,'evidence');tab=key;draw();usage.count(key==='checks'?'checks':'notes',true,task.root)},{'aria-current':tab === key ? 'page' : undefined}))),
    tab === 'checks' ? acceptance(task) : handoffBox(task.id),
  ]
}
function requestBody(row) {
  const w = words()
  const relation = row.associated
  return [
    relation && button('related',[icon('layers',15),cut(relation.title),icon('right',14)],()=>openTask(relation.id),{class:'related'}),
    row.kind === 'ask' ? fields([[tr('等待','Waiting on'),row.who],[tr('发起时间','Created'),dateLabel(row.created,true)]]) :
      [fields([[w.why,row.reason],[w.target,row.target],[w.command,row.command && el('pre',{},row.command)],...(row.facts ?? []).map(f=>[w.read,f])]),
       row.plan && el('section',{class:'plan'},el('h3',{},w.unchecked), fields([[w.impact,row.plan.impact],[w.rollback,row.plan.rollback || (row.plan.no_rollback && w.noUndo)],[w.evidence,row.plan.evidence]])),
       !state.demo && !mayAnswer(board(),CHANNEL) && el('p',{class:'issue'},
         tr('首次使用请在终端确认开启。之后在这里直接批准或拒绝。开启通道不会批准任何请求。','Confirm in Terminal once to enable direct decisions. Setup does not approve any request.'))],
  ]
}
function move(delta) {
  const next = visible[visible.findIndex(r=>r.key===selected)+delta]
  if (next) choose(next.key)
}
function backToList() {
  showResults=false
  narrowDetail = expanded = false
  draw()
  document.querySelector('.ticket[aria-current]')?.focus()
}
function openTask(id, captured=false) {
  const fromWorkbench = section==='waiting' || section==='home'
  resetDesk()
  if (fromWorkbench && captured && board()?.open.some(t=>t.id===id && t.attention?.personal)) section='waiting'
  if (board()?.closed.some(t=>t.id===id)) section='closed'
  if (id) selected = (board()?.closed.some(t=>t.id === id) ? 'closed' : board()?.open.find(t=>t.id === id)?.blocked ? 'blocked' : 'open') + ':' + id
  state.page = null
  choose(selected)
}
function inspector(row) {
  if (!row) return el('section',{class:'inspector quiet'},icon('layers',32),
    !state.demo && collaboration && !query && section==='waiting' ? [tr('今天没有待你处理的事项','Nothing needs you right now'),
      button('first-note',tr('记一件事','Capture'),collaboration.capture(''),{class:'primary'}),
      !collaboration.joined() && button('first-team',tr('创建或加入团队','Create or join a team'),()=>select('team'))] :
      tr('选择左侧事项查看详情','Select an item for details'))
  const pos = visible.indexOf(row)
  const kind = statusOf(row)
  const labels = { ...captions(), paused:tr('已暂停','Paused'), queued:tr('待开始','Queued'), stalled:tr('进展停滞','Stalled'),
    closed:row.state === 'integrated' ? tr('GitHub 已合并','Merged on GitHub') :
      row.state === 'cancelled' ? tr('已取消','Cancelled') : tr('已结束','Closed'),
    blocked:blocker(row), request:tr('待审批','Approval') }
  const isTask = ['open','closed','blocked'].includes(row.kind)
  const id = row.id
  const focusLabel = expanded ? tr('退出专注阅读','Leave focus mode') : tr('专注阅读','Focus mode')
  return el('section',{class:'inspector'},
    el('div',{class:'actions'},
      narrow.matches && tool('back','back',words().back,backToList),
      txt(kind === 'request' ? tr('审批详情','Approval') : kind === 'ask' ? tr('请求详情','Question') : kind==='initiative' ? tr('项目概览','Overview') : tr('任务详情','Task details'),'context'),
      el('div',{class:'tools'},
        tool('previous','up',tr('上一项','Previous'),()=>move(-1),{disabled:pos===0}),
        tool('next-item','down',tr('下一项','Next'),()=>move(1),{disabled:pos===visible.length-1}),
        !narrow.matches && tool('expand',expanded?'collapse':'expand',focusLabel,()=>{expanded=!expanded;draw()}))),
    el('div',{class:'paper','data-row':row.key},el('div',{class:'sheet'},
      kind!=='initiative' && el('div',{class:'eyebrow'},txt([statusIcon(row),labels[kind]],'tag '+kind),
        id && section!=='blocked' && button('copy-id',[cut(id),icon('copy',13)],async()=>{
          try { await navigator.clipboard.writeText(id); say(tr('编号已复制','ID copied'), 'success') } catch { say(id) }
        },{class:'copy-id',title:tr('复制编号','Copy ID')})),
      el('h1',{},row.title || row.what),
      isTask && row.queue_action && el('p',{class:'next-hint'},queueStep(row,tr,clock)),
      isTask && !state.demo && review.lead(row,tab==='notes' ? state.handoffs[row.id]?.checkpoints?.at(-1) : null),
      (isTask || row.kind==='shared') && !state.demo && review.questions(row,state.handoffs[row.id]),
      row.kind==='initiative' ? review.overview(row) : row.kind==='shared' ? collaboration.detail(row) : isTask ? taskBody(row) : requestBody(row))),
    isTask && tab === 'checks' && accepting?.bar(inspected(row)),
    row.kind === 'request' && el('footer',{class:'decision'},
      state.problem && !state.demo ? txt(words().stale,'bad') : answers(row)))
}
function landing() {
  const busy = !state.problem && !board()
  const error = !state.demo && state.problem
  const retry = panel && { missing:tr('安装后刷新','Refresh after installing'), old:tr('更新后刷新','Refresh after updating') }[error?.kind]
  return el('div',{class:'landing'},
    small.matches && tool('menu','menu',tr('导航','Navigation'),()=>{drawer=true;draw()}),
    el('section',{},el('div',{class:'stack-art'},el('i'),el('i'),el('b',{},icon(error?'shield':'list',38))),
      error ? trouble() : [
        el('h1',{},busy ? slow ? tr('仍在读取本机任务','Still reading local tasks') : tr('正在读取工作区','Opening workspace') : tr('工作区已就绪','Your workspace is ready')),
        (!busy || !panel) && el('p',{},busy ? tr('你可以先浏览示例，任务会在后台继续加载。','Explore an example while tasks load in the background.') :
          tr('在项目中创建 Harness 任务后，审批、验收和交接会出现在这里。','Create a Harness task in a project to see approvals, checks and handoffs here.')),
        busy && txt('','spinner')],
      !panel && !error && !state.demo && button('preview',[icon('demo'),words().example],example,{class:'primary'}),
      !busy && (panel || !/board did not answer/.test(error?.text)) && tauri && !state.demo && button('refresh',[icon('sync'),retry || words().refresh],refresh,{disabled:refreshing,class:retry?'primary':undefined})))
}
function paintDesk(view) {
  const data = board()
  const bar = document.getElementById('bar')
  const railTop = bar.querySelector('.side-scroll')?.scrollTop || 0
  const feed = view.querySelector('.feed')
  const paper = view.querySelector('.paper, .impact-page, .manager-home')
  const feedTop = feed?.scrollTop
  const paperTop = paper?.scrollTop
  const previous = selected
  const source = state.demo ? section : section==='waiting'?'attention': ['all','project'].includes(section)?'tracking':section
  visible = section==='home' ? [] : state.demo ? queue(data,source,project,query,order) : desktopRows(source,{project,query,order,raw,selected,filter:teamFilter})
  if (!state.demo && source==='tracking' && !raw && !teamFilter && !query && !visible.some(r=>r.key===selected && r.kind!=='initiative' && attention.initiative(r)!==project)) {
    visible=attention.portfolio(visible,project,review.memory(),order)
  }
  if (section === 'blocked') {
    if (onlyLate) visible = visible.filter(t => t.deadline && minutesBetween(now(),t.deadline)<0)
    picked = new Map(selectableBlocks(visible,picked).map(t=>[t.id,t.block_revision]))
  }
  let row = visible.find(item=>item.key===selected)
  if (!row && visible.length) {
    row = visible[0]
    selected = row.key
    tab = 'checks'
    if (previous && !showResults) narrowDetail = expanded = false
  }
  if (!row && data && !showResults) { selected = ''; expanded = narrowDetail = false }
  const phone = state.page === PHONES
  const dashboard = ['home','team','bulletins','impact','governance'].includes(section) && !phone
  const single = dashboard || phone || !data || (state.demo && !queue(data,'all','','','default').length)
  const detailMode = narrow.matches ? narrowDetail : expanded
  document.body.className = ['desktop',drawer && 'drawer',!single && detailMode && 'reading',single && 'single'].filter(Boolean).join(' ')
  bar.replaceChildren(...drawn(sidebar(data)))
  bar.querySelector('.side-scroll').scrollTop = railTop
  const full = phone ? el('div',{class:'pair-page'},button('back',[icon('back'),words().back],()=>go(null)),phonesPage()) :
    section === 'home' ? data ? manager.page() : landing() :
    section === 'governance' ? governance?.page() ?? governancePlaceholder() : section === 'impact' ? impactPage() :
    dashboard ? collaboration.page(section==='bulletins') : single ? landing() : null
  view.replaceChildren(...drawn([
    drawer && small.matches && button('dismiss','',()=>{drawer=false;draw()},{class:'scrim','aria-label':words().back}),
    state.demo && guide(),
    !state.demo && state.problem && !single && el('div',{class:'stale',role:'alert'},words().stale,button('retry',words().refresh,refresh,{disabled:refreshing})),
    full || [queuePane(),showResults && batch ? resultPane() : inspector(row)],
  ]))
  const list = view.querySelector('.feed')
  if (list && feed?.dataset.scope===list.dataset.scope) list.scrollTop=feedTop
  const next = view.querySelector('.paper, .impact-page, .manager-home')
  if (next && paper?.dataset.row===next.dataset.row) next.scrollTop=paperTop
  const active = !showResults && !single && row && ['open','closed','blocked'].includes(row.kind) && (!narrow.matches || narrowDetail) ? row.id : null
  if (!phone) state.page = active
  clearTimeout(pendingRead)
  if (active && !state.handoffs[active] && (!state.problem || state.demo)) pendingRead = setTimeout(()=>loadHandoff(active),100)
}
function switchLanguage() {
  state.lang = state.lang === 'zh' ? 'en' : 'zh'
  storage.setItem('lang',state.lang)
  draw()
}
function workspaceChanged() {
  clearTimeout(pendingRead)
  for (const dialog of document.querySelectorAll('dialog')) {
    if (dialog.open) dialog.close()
    dialog.replaceChildren()
  }
  document.body.className = 'desktop single switched'
  document.getElementById('bar').replaceChildren()
  notices.reset()
  document.getElementById('view').replaceChildren(el('div',{class:'landing'},
    el('section',{role:'alert'},
      el('h1',{},tr('工作区已切换','Workspace changed')),
      el('p',{},tr('重新加载面板以查看当前工作区。','Reload the panel to see the current workspace.')),
      button('reload-panel',tr('重新加载','Reload'),()=>location.reload(),{class:'primary'}))))
}
function handleKey(event) {
  if (panel?.expired) return
  if (orca?.active() || accepting?.active() || collaboration?.active()) return
  if (onPhone) {
    if (event.key === 'Escape' && state.page) go(null)
    return
  }
  if (event.isComposing) return
  if (['home','team','bulletins','impact','governance'].includes(section) && state.page !== PHONES && !drawer) {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase()==='k') {
      event.preventDefault(); select('all'); document.getElementById('lookup')?.select(); return
    }
    if (event.key === 'Escape') select('all')
    return
  }
  if (event.key === 'Escape') {
    if (drawer) { drawer=false;draw() }
    else if (state.page===PHONES) go(null)
    else if (event.target.id==='lookup') { search(''); document.getElementById('lookup')?.blur() }
    else backToList()
    return
  }
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase()==='k') {
    event.preventDefault()
    expanded=narrowDetail=drawer=false
    draw()
    document.getElementById('lookup')?.select()
    return
  }
  if (event.target.id==='lookup' && visible.length && ['Enter','ArrowDown'].includes(event.key)) {
    event.preventDefault()
    document.getElementById('view').focus()
    choose(selected)
    return
  }
  if (event.target.closest('.batchbar,.blocktools,#feedback')) return
  if (state.page===PHONES || drawer || event.target.closest('input,textarea,select,summary,pre') || event.metaKey || event.ctrlKey || event.altKey) return
  if (['ArrowDown','ArrowUp'].includes(event.key)) {
    event.preventDefault()
    move(event.key==='ArrowDown'?1:-1)
  } else if (event.key==='Enter' && selected && (!event.target.closest('button') || event.target.closest('.ticket'))) {
    event.preventDefault()
    expanded = !expanded
    narrowDetail=true
    draw()
  }
}

function draw() {
  if (composing || panel?.expired) return
  // Keep the first frame in place through initial listener registration and
  // the first board read. A real error or an empty board is ready to render.
  if (!board() && !state.problem && !onPhone && !panel && document.getElementById('startup')) return
  const w = words()
  const paper = document.querySelector('.paper')
  const scroll = paper?.scrollTop
  const held = document.activeElement?.dataset?.key
  const caret = document.activeElement?.selectionStart
  // What the person unfolded and scrolled to, on this page only.
  const view = document.getElementById('view')
  const page = `${state.demo ? state.frame : ''} ${state.page} ${selected}`
  const kept = view.dataset.page === page ? [...view.querySelectorAll('details[data-key], pre[data-key]')].map(node => [node.dataset.key, node.open, node.scrollTop]) : []
  view.dataset.page = page
  document.documentElement.lang = state.lang
  const task = state.page && board() && [...board().open, ...board().closed].find(task => task.id === state.page)
  if (!onPhone) {
    paintDesk(view)
    if (desktop && !ready && state.board && !state.problem && !state.demo) {
      ready = true
      window.dispatchEvent(new CustomEvent('harness-ready'))
    }
  } else {
    document.getElementById('bar').replaceChildren(...drawn([
      task || state.page === PHONES ? button('back', `← ${w.back}`, () => go(null)) : el('strong', {}, w.board),
      el('span', { class: 'dim' }, state.demo ? '' : dot(board()?.engineer.name, state.readAt && w.readAt(new Date(state.readAt).toLocaleTimeString(state.lang)))),
      !onPhone && exampleButton(),
      state.demo && tauri && button('leave', w.leave, () => { state.demo = null; forget(); state.page = null; draw() }),
      tauri && !state.demo && button('refresh', w.refresh, refresh),
      tauri && !panel && !state.demo && !onPhone && state.page !== PHONES && button('phones', w.phones.open, () => go(PHONES)),
      !onPhone && languageButton()]))
    view.replaceChildren(...drawn([
      state.demo && guide(),
      !state.demo && state.problem && trouble(),
      !state.demo && !state.problem && !board() && el('p', { class: 'dim' }, '…'),
      state.page === PHONES ? phonesPage() : board() && state.problem?.kind !== 'unpaired' && (task ? detail(task) : overview()),
      phoneMenu(),
    ]))
  }
  const find = key => document.querySelector(`[data-key="${CSS.escape(key)}"]`)
  for (const [key, open, top] of kept) {
    const node = find(key)
    if (!node) continue
    if (open !== undefined) node.open = open
    node.scrollTop = top
  }
  // Restore the scroll offset after details expand, not while the page
  // is still shorter than it was when the user scrolled.
  const nextPaper = view.querySelector('.paper')
  if (paper && nextPaper && nextPaper.dataset.row === paper.dataset.row) nextPaper.scrollTop = scroll
  // A redraw must not take the keyboard away from the person.
  if (held) find(held)?.focus({ preventScroll: true })
  if (typeof caret === 'number') find(held)?.setSelectionRange?.(caret, caret)
}

// Load the inspector's dependencies concurrently. Governance and its job
// history are substantial and are only needed when that section is opened.
const [agent,accept,attention,team,management,reviewModule] = onPhone ? [] : await Promise.all([
  tauri && import('./orca.js'), import('./accept.js'), import('./attention.js'),
  tauri && import('./team.js'), panel && import('./manager.js'), import('./review.js')
])
const orca = tauri && !onPhone ? agent.orcaPanel({
  el,button,tr,icon,invoke:perform
}) : null
const accepting = !onPhone ? accept.acceptPanel({
  el,button,tr,icon,draw,say,wrong,refresh,
  invoke:perform,
  context:()=>({demo:Boolean(state.demo),board:board(),stale:Boolean(state.problem),pretend:words().pretend,staleText:words().stale,orca}),
  review:id=>{select('waiting');choose('request:'+id)},
  settled:async(id,closed)=>{
    await refresh('write')
    if (closed && state.board?.closed.some(t=>t.id===id)) openTask(id)
    draw()
  },
}) : null
let governance, loadingGovernance, governanceFailed = false
function governancePlaceholder() {
  return el('section',{class:'impact-page'},el('div',{class:'impact-inner'},
    small.matches && tool('menu','menu',tr('导航','Navigation'),()=>{drawer=true;draw()}),
    el('h1',{},captions().governance),
    governanceFailed ? [
      el('p',{role:'alert'},tr('任务治理加载失败','Could not load task governance')),
      button('govern-retry',tr('重试','Retry'),openGovernance)
    ] : el('p',{role:'status'},tr('正在加载…','Loading…'))))
}
async function openGovernance() {
  if (governance) return governance.reload()
  if (loadingGovernance) return draw()
  governanceFailed = false
  draw()
  try {
    loadingGovernance = import('./governance.js')
    const {governDesk} = await loadingGovernance
    governance = governDesk({
      el,button,tr,draw,wrong,refresh,board,openTask,clock,
      live:()=>!state.demo && !panel?.expired, stale:()=>!board() || !!state.problem,
      invoke:input=>perform('govern',{input}),
      menu:()=>small.matches && tool('menu','menu',tr('导航','Navigation'),()=>{drawer=true;draw()}),
    })
  } catch {
    governanceFailed = true
  } finally {
    loadingGovernance = null
  }
  if (section!=='governance' || state.demo || panel?.expired) return
  return governance ? governance.reload() : draw()
}
const collaboration = tauri && !onPhone ? team.teamDesk({
  el,button,tr,draw,say,wrong,refresh,board,openTask,select,live:()=>!state.demo && !panel?.expired,
  invoke:perform,
  menu:()=>small.matches && tool('menu','menu',tr('导航','Navigation'),()=>{drawer=true;draw()}),
}) : null
const manager = panel ? management.managerDesk({
  el,button,tr,clock,board,state,panel,draw,say,wrong,words,refresh,requestCard,openTask,
  active:()=>section==='home' && !document.hidden && !panel.expired,
  review:row=>{select('waiting');choose(row.key)},
  menu:()=>small.matches && tool('menu','menu',tr('导航','Navigation'),()=>{drawer=true;draw()}),
  capture:()=>collaboration.capture(''),extras:()=>collaboration.rows(),progress:()=>select('all'),
}) : null
const review = !onPhone ? reviewModule.reviewDesk({
  el,button,tr,draw,board,openTask,select,clock,storage,
  showChecks:()=>{
    tab='checks'
    draw()
    const target=document.querySelector('[data-key="tab-checks"]')
    target?.focus({preventScroll:true})
    target?.scrollIntoView({block:'start'})
  },
  inspect:(row,branch)=>{
    if (!row) return collaboration.capture(branch)()
    resetDesk(); raw=true; choose(row.key)
  },
}) : null
function desktopRows(scope,options={}) {
  return attention.deskRows(board(),{scope,...options,extra:collaboration?.rows() || []})
}
async function followLink() {
  const id=await tauri.core.invoke('take_task_link')
  if (!id || orca?.active()) return
  if (state.demo) { forget(); state.demo=null }
  if (!state.board) await refresh()
  const task=[...(state.board?.open||[]),...(state.board?.closed||[])].find(t=>t.id===id)
  if (!task) return say(tr('当前任务列表里找不到这项工作。','Task is not on this board.'))
  openTask(id)
}

document.addEventListener('keydown', handleKey)
if (!onPhone) {
  narrow.addEventListener('change', () => { expanded = narrowDetail = false; draw() })
  small.addEventListener('change', () => { drawer = false; draw() })
}

if (tauri) {
  if (panel) {
    // Hidden panels skip polling. Revalidate before offering a previously
    // displayed action on return, even when the last read was successful.
    document.addEventListener('visibilitychange',()=>{
      if (document.hidden || panel.expired || state.deciding) return
      if (state.board) {
        state.problem = {kind:'stale',text:words().stale}
        draw()
      }
      refresh('restore')
    })
  } else {
    await Promise.all([
      tauri.event.listen('board', event => receive(event.payload)),
      tauri.event.listen('phones', event => { state.phones = event.payload; draw() }),
      tauri.event.listen('task', event => { if (state.demo) forget(); state.demo = null; openTask(event.payload) }),
      orca && tauri.event.listen('open-task-link',followLink),
    ])
  }
  draw()
  await refresh()
  if (collaboration) {
    collaboration.reload()
    setInterval(()=>{
      if (document.hidden || state.demo || panel?.expired) return
      if (panel && !accepting?.busy() && !collaboration.active() && !state.deciding) refresh('poll')
      collaboration.reload()
    },30000)
  }
  if (!onPhone) setInterval(()=>{
    if (governance && section==='governance' && !document.hidden && !state.demo && !panel?.expired &&
        !document.activeElement?.matches('input,select') && getSelection().isCollapsed) governance.poll()
  },5000)
  if (orca && !panel) await followLink()
  // Time left goes on while nothing else changes; not under a selection the person is making.
  setInterval(() => {
    if (panel?.expired) return
    if (state.page === PHONES) phones() // A code runs out by itself.
    else if (!panel && !state.page && getSelection().isCollapsed) draw()
  }, 60_000)
} else {
  await example()
}

// The journal is small. Model-call accounting may take much longer, so load it separately.
async function loadImpact(days, force = false) {
  period = days
  const cached = reports.get(days)
  if (!force && cached && (cached.loading || Date.now() - cached.loaded < 60000)) {
    impact = cached
    return draw()
  }
  const report = impact = {days,loading:true}
  reports.set(days,report)
  draw()
  for (const usage of [false,true]) {
    try {
      const result = await tauri.core.invoke('impact',{days,usage})
      Object.assign(report,result)
    } catch (error) {
      report[usage ? 'usageError' : 'error'] = wrong(error)
    }
    if (report === impact && section === 'impact') draw()
    if (report.error) break
  }
  report.loading = false
  if (report.usage) report.loaded = Date.now()
  if (report === impact && section === 'impact') draw()
}
function impactPage() {
  const r = impact
  const head = el('header',{class:'impact-head'},
    small.matches && tool('menu','menu',tr('导航','Navigation'),()=>{drawer=true;draw()}),
    el('h1',{},captions().impact),
    el('div',{class:'range'},[7,30].map(n=>button('period-'+n,tr('近 '+n+' 天',n+' days'),()=>loadImpact(n),
      {'aria-pressed':String(n===period)}))),
    tool('impact-refresh','sync',words().refresh,()=>loadImpact(period,true),{disabled:!!r?.loading}))
  const page = (...content) => el('section',{class:'impact-page','data-row':'impact-'+period},
    el('div',{class:'impact-inner'},head,content))
  if (!r?.counts) return page(r?.error ? el('div',{class:'issue'},r.error,button('retry-report',words().refresh,()=>loadImpact(period))) :
    el('p',{class:'pending'},txt('','spinner'),tr('正在读取本机记录…','Reading local activity…')))
  const c=r.counts, usage=r.usage
  const num=n=>n.toLocaleString(state.lang)
  const sec=Number(storage.getItem('seconds-per-decision')) || 30
  const saved=sec*c.automatic
  const time=saved<60 ? tr(saved+' 秒',saved+'s') : tr(Number((saved/60).toFixed(1))+' 分钟',Number((saved/60).toFixed(1))+' min')
  const metric=(label,value,note,symbol)=>el('div',{class:'metric'},
    el('div',{},icon(symbol,16),label),el('strong',{},value),el('p',{},note))
  const events=Object.entries(r.daily).sort(([a],[b])=>a.localeCompare(b))
  const max=Math.max(1,...events.map(([,v])=>v.requests+v.automatic))
  const chart=el('div',{class:'trend'},events.map(([day,v],i)=>{
    const svg=document.createElementNS('http://www.w3.org/2000/svg','svg')
    svg.setAttribute('viewBox','0 0 20 100')
    svg.setAttribute('preserveAspectRatio','none')
    const height=90/max
    let y=100
    for(const [key,color] of [['requests','var(--bars)'],['automatic','var(--accent)']]) {
      const rect=document.createElementNS(svg.namespaceURI,'rect')
      y-=v[key]*height
      for(const [attr,val] of Object.entries({x:0,y,width:20,height:v[key]*height,fill:color}))rect.setAttribute(attr,val)
      svg.append(rect)
    }
    const title=day+' · '+tr('自动放行 ','Automatic ')+v.automatic+' · '+tr('新申请 ','New requests ')+v.requests
    const label=events.length<10 || i%6===0 ? day.slice(5).replace('-','/') : ''
    return el('div',{title,role:'img','aria-label':title},svg,el('small',{},label))
  }))
  const coverage=usage ? tr('完整记录 '+usage.known+' / '+usage.sources+' 个来源',usage.known+' / '+usage.sources+' complete sources') : ''
  return page(
    el('p',{class:'stamp'},tr('本机所有项目','All local projects'),' · ',clock(r.at)),
    el('div',{class:'metrics'},
      metric(tr('减少人工审批','Approvals avoided'),num(c.automatic),tr('长期授权自动放行次数','Standing grant hits'),'shield'),
      metric(tr('节省注意力 · 估算','Attention saved · est.'),time,tr('每次按 '+sec+' 秒计算',sec+' seconds per decision'),'history'),
      metric(tr('已记录 Token 消耗','Recorded tokens'),usage?.tokens!=null ? num(usage.tokens) : usage || r.usageError ? '—' : '…',
        usage ? coverage : r.usageError ? tr('读取失败，可刷新','Refresh to retry') : tr('正在汇总用量','Loading usage'),'layers'),
      metric(tr('少发 Token · 估算','Prompt tokens avoided · est.'),num(c.prompt_estimate),tr('仅计省去的审批提问','Omitted approval questions only'),'ask')),
    el('section',{class:'report-section'},
      el('div',{class:'legend'},el('h2',{},tr('审批活动','Approval activity')),
        txt([el('i'),tr('自动放行 ','Automatic '),num(c.automatic)]),
        txt([el('i'),tr('新申请 ','New requests '),num(c.requests)])),
      chart,
      el('div',{class:'stats-line'},tr('人工决定 ','Manual decisions '),el('b',{},num(c.decisions)),
        tr('完成任务 ','Tasks completed '),el('b',{},num(c.completed)),
        tr('缓存读取 Token ','Cache reads '),el('b',{},usage?.tokens!=null ? num(usage.cache_read) : '—'))),
    el('section',{class:'report-notes'},
      el('h2',{},tr('统计口径','How this is calculated')),
      el('label',{},tr('每次人工审批用时','Time per decision'),
        el('select',{'data-key':'duration',onchange:event=>{storage.setItem('seconds-per-decision',event.target.value);draw()}},
          [10,30,60,120].map(n=>el('option',{value:n,selected:n===sec},tr(n+' 秒',n+'s')))),
        tr('调整后只影响注意力估算。','Only affects the time estimate.')),
      el('p',{},tr('每次命中长期授权按少一次人工审批估算。按本机日志统计，图表以 UTC 自然日分组，首尾天可能不完整。','Each standing grant hit counts as one avoided decision. UTC days at the edges may be partial.')),
      el('p',{},tr('用量只统计可读取的模型记录，含输入、输出和缓存。少发量假设每次自动放行省去一条同内容的提问，按每 4 个 ASCII 字符或每个其他字符约 1 Token 估算，不代表实际账单降幅。','Usage includes recorded input, output and cache tokens. The estimate assumes one omitted question per automatic approval, at one token per four ASCII characters or one other character. It is not measured billing savings.')),
      usage && usage.tokens==null && el('p',{},tr('当前范围内没有可用的 Token 记录。','No token usage was recorded for this period.')),
      usage?.failed>0 && el('p',{class:'warn'},tr('部分项目无法汇总。','Some projects could not be included.')),
      r.usageError && el('p',{class:'bad'},r.usageError)))
}
