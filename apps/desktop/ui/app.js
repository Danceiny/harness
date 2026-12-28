// The acceptance desk. It draws what the harness CLI answered, and passes on the human's yes or no. Text from a
// record only ever becomes a text node: a task title is not markup.
import { matching, answer, counts, holds, isOpen, mayAnswer, minutesBetween, mustName, named, sorted, span, standing, verdict, waiting } from './model.js'
import { WORDS } from './words.js'

const INSTALL = 'curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh'
const SIGNS = { pass: '✓', fail: '✗', waived: '!', skip: '–', unchecked: '·', stale: '?' }
const TONES = { accepted: 'good', ready: 'good', open: 'bad', blocked: 'warn', waived: 'warn' }
// The window's own bridge, or the phone app's, which has the same shape.
const tauri = window.__TAURI__
const onPhone = tauri?.phone === true
const CHANNEL = onPhone ? 'phone' : 'desktop'
const PHONES = '#phones'

const state = {
  lang: (localStorage.getItem('lang') ?? navigator.language).startsWith('zh') ? 'zh' : 'en',
  board: null, problem: null, readAt: '', page: null, demo: null, frame: 0,
  runs: {}, handoffs: {}, shown: new Set(),
  typed: {}, deciding: '', movedAt: 0,
  phones: null, pairing: { address: '', code: '' }, busy: false,
}
const words = () => WORDS[state.lang]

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
  return tauri.core.invoke(kind, { id, root })
}

function receive(reading) {
  state.problem = reading.problem ?? null
  if (reading.board) {
    if (state.board && state.board.at === reading.board.at && JSON.stringify(state.board) === JSON.stringify(reading.board)) return draw()
    const list = one => JSON.stringify(one?.requests.map(({ id, digest }) => [id, digest]))
    if (state.board && list(state.board) !== list(reading.board)) state.movedAt = performance.now()
    state.board = reading.board
    state.readAt = new Date().toISOString()
    if (state.page && state.page !== PHONES && !state.demo) loadHandoff(state.page)
  }
  draw()
}

async function refresh() {
  if (!tauri || refreshing) return
  refreshing = true
  slow = false
  const timer = setTimeout(() => { slow = true; draw() }, 4000)
  draw()
  try {
    receive(await tauri.core.invoke('board'))
  } catch (error) {
    state.problem = { kind: 'failed', text: wrong(error) }
  } finally {
    clearTimeout(timer)
    refreshing = false
    draw()
  }
}

/** The desktop's side of pairing: every command answers with the whole list. */
async function phones(command = 'phones', given = {}) {
  try {
    state.phones = await tauri.core.invoke(command, given)
  } catch (error) {
    say(wrong(error))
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
    await tauri.core.invoke('decide', { id: one.id, digest: one.digest, what: one.what, approve, target: approve ? (state.typed[one.digest] ?? '').trim() : '' })
    say(!approve ? w.denied(one.what) : holds(one) ? w.approvedTerms(one.what) : w.approved(one.what))
  } catch (error) {
    say(wrong(error))
  }
  state.deciding = ''
  await refresh()
}

async function example() {
  try {
    state.demo = await (await fetch('demo.json')).json()
  } catch (error) {
    return say(wrong(error))
  }
  section = 'overview'
  query = ''
  forget()
  Object.assign(state, { frame: 0, page: null })
  draw()
}

const wrong = error => (error?.kind === 'old' ? words().old : String(error?.text ?? error))

async function loadHandoff(id) {
  const bucket = state.handoffs
  const pending = {}
  bucket[id] = pending
  draw()
  try {
    const result = await ask('handoff', id)
    if (bucket[id] === pending) bucket[id] = result
  } catch (error) {
    if (bucket[id] === pending) bucket[id] = { problem: wrong(error) }
  }
  draw()
}

// Read again each time it is opened: whether the record still matches its digest can change.
async function toggleRun(id, root) {
  if (state.shown.delete(id)) return draw()
  state.shown.add(id)
  draw()
  try {
    state.runs[id] = await ask('evidence', id, root)
  } catch (error) {
    state.runs[id] = { problem: wrong(error) }
  }
  draw()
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

let quiet
function say(text) {
  document.getElementById('said').textContent = text
  clearTimeout(quiet)
  if (text) quiet = setTimeout(() => say(''), 12_000)
}

async function copy(text) {
  try {
    await navigator.clipboard.writeText(text)
    say(words().copied(text))
  } catch {
    say(words().notCopied(text))
  }
}

function answers(one) {
  const w = words()
  if (!state.demo && !mayAnswer(board(), CHANNEL)) {
    return [
      button(`deny-${one.id}`, w.copyDeny, () => copy(answer('deny', one.id))),
      button(`approve-${one.id}`, w.copyApprove, () => copy(answer('approve', one.id, mustName(one)))),
    ]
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
  return el('div', { class: 'dim' }, el('p', {}, onPhone ? w.allowPhone : w.allow), el('pre', { tabindex: '0' }, `harness auth channel ${CHANNEL}`), el('p', {}, w.copyFirst))
}

function blockedCard(task) {
  const w = words()
  return el('article', { class: 'card warn' },
    el('h3', {}, task.title),
    fields([[w.needs, task.blocked.need], [w.reason, task.blocked.reason], [w.recommends, task.blocked.recommend]]),
    el('footer', {}, el('span', { class: 'id' }, task.id), button(`open-${task.id}`, w.details, () => go(task.id))))
}

function taskRow(task) {
  if (!onPhone && task.acceptance.tree === 'deferred') {
    return el('li', {}, button('task-' + task.id, [
      el('span', { class: 'title' }, task.title),
      el('span', { class: task.blocked ? 'warn' : 'priority' }, task.blocked ? tr('受阻', 'Blocked') : task.priority),
      el('span', { class: 'dim' }, dot(task.root.split('/').pop(), task.branch, due(task))),
    ], () => go(task.id), { class: 'row' }))
  }
  const { passed, total } = counts(task)
  const stand = standing(task)
  const own = sorted(task.acceptance.items).filter(isOpen)
  const missing = stand === 'open' && own.slice(0, 2).map(item => item.text).join(' / ') + (own.length > 2 ? ` +${own.length - 2}` : '')
  return el('li', {}, button(`task-${task.id}`, [
    el('span', { class: 'title' }, task.title),
    el('span', { class: `stand ${TONES[stand] ?? ''}` }, stands(task)),
    el('span', { class: 'dim' }, dot(task.root.split('/').pop(), task.closed ? ago(task.closed) : due(task))),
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

function runBox(id) {
  const w = words()
  const run = state.runs[id]
  if (!run) return el('div', { class: 'run dim' }, '…')
  if (run.problem) return el('div', { class: 'run bad' }, run.problem)
  const { evidence: made, integrity } = run
  return el('div', { class: 'run' },
    el('code', {}, made.command),
    el('p', { class: 'dim' }, dot(
      made.timed_out ? w.timedOut : w.exit(made.exit_code), w.took(made.duration_s), clock(made.started),
      made.head && w.at(made.head.slice(0, 12)), made.dirty && w.dirty)),
    el('p', { class: integrity.state === 'altered' ? 'bad' : 'dim' }, w.integrity[integrity.state] ?? integrity.state),
    run.output ? el('pre', { tabindex: '0', 'data-key': `log-${id}` }, run.output) : el('p', { class: 'dim' }, w.noOutput),
    run.output && !run.output_complete && el('p', { class: 'dim' }, `${w.cut} `, el('code', {}, `harness evidence show ${id} --log`)),
    el('p', { class: 'id' }, id))
}

function itemRow(item, tree, root) {
  const w = words()
  const how = verdict(item, tree)
  const isRun = item.evidence.startsWith('E-')
  const isShown = state.shown.has(item.evidence)
  return el('li', { class: `item ${how}` },
    el('span', { class: 'sign', 'aria-hidden': 'true' }, SIGNS[how]),
    el('div', {},
      el('span', {}, item.text, el('span', { class: 'how' }, w.verdict[how])),
      item.status === 'waived' && el('p', { class: 'dim' }, dot(item.why, item.waived_until && w.until(clock(item.waived_until)))),
      !isRun && item.evidence && el('p', { class: 'dim' }, item.evidence)),
    isRun && button(`run-${item.id}`, isShown ? w.close : w.evidence, () => toggleRun(item.evidence, root), { 'aria-expanded': String(isShown) }),
    isRun && isShown && runBox(item.evidence))
}

function handoffBox(id) {
  const w = words()
  const got = state.handoffs[id]
  if (!got || (!got.problem && got.text === undefined)) return el('p', { class: 'dim' }, tr('正在读取交接记录…', 'Reading handoff…'))
  if (got.problem) return el('p', { class: 'bad' }, got.problem)
  if (!got.text) return el('p', { class: 'dim' }, w.noHandoff)
  const last = got.checkpoints.at(-1) ?? ''
  const [at, ...note] = last.split(' ')
  return [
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
    el('p', { class: `stand ${TONES[standing(task)] ?? ''}` }, dot(pending ? task.priority : stands(task), due(task))),
    task.blocked && blockedCard(task),
    fields([[w.goal, task.goal], [w.outcome, task.summary]]),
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
  const step = to => { forget(); state.frame = to; if (state.page) loadHandoff(state.page); draw() }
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
const languageButton = () => button('language', words().language, () => { state.lang = state.lang === 'zh' ? 'en' : 'zh'; localStorage.setItem('lang', state.lang); draw() })

/** What a narrow bar has no room for. */
const phoneMenu = () => onPhone && !state.page && el('nav', { class: 'last' }, exampleButton(), languageButton(),
  !state.demo && board() && state.problem?.kind !== 'unpaired' && button('leave-computer', words().leaveComputer, leave))

const tr = (zh, en) => state.lang === 'zh' ? zh : en
let section = 'overview'
let query = ''
let refreshing = false
let slow = false

function select(name) {
  section = name
  query = ''
  go(null)
}

function navigation() {
  const w = words()
  const data = board()
  const tab = (key, label, n) => button('nav-' + key, [label, n != null && el('span', {}, n)], () => select(key),
    { 'aria-current': section === key && state.page !== PHONES ? 'page' : undefined })
  const status = state.demo ? tr('示例数据', 'Example data') : state.problem ? tr('读取失败', 'Read failed') :
    refreshing || !data ? tr('正在读取', 'Reading') : w.readAt(new Date(state.readAt).toLocaleTimeString(state.lang))
  return [
    el('div', { class: 'brand' }, el('b', {}, 'H'), 'Harness'),
    el('nav', { class: 'tabs' },
      tab('overview', w.board),
      tab('waiting', tr('待我处理', 'Needs me'), data && waiting(data)),
      tab('open', tr('进行中', 'Open'), data?.open.length),
      tab('closed', tr('最近结束', 'Closed'), data?.closed.length)),
    el('div', { class: 'utilities' },
      state.demo ? tauri && button('leave', w.leave, () => { state.demo = null; forget(); select('overview') }) : exampleButton(),
      tauri && !state.demo && button('phones', w.phones.open, () => go(PHONES)),
      languageButton()),
    el('div', { class: 'identity' }, el('strong', {}, data?.engineer.name || tr('本机工作区', 'Local workspace')),
      el('small', { class: state.problem && !state.demo ? 'bad' : 'dim' }, status)),
  ]
}

function workspace(task) {
  const w = words()
  const data = board()
  const labels = { overview: tr('工作台', 'Workspace'), waiting: tr('待我处理', 'Needs me'), open: tr('进行中', 'Open tasks'), closed: tr('最近结束', 'Recently closed') }
  const heading = task || state.page === PHONES
    ? button('back', '← ' + w.back, () => go(null)) : el('h1', {}, labels[section])
  return [
    el('div', { class: 'toolbar' }, heading,
      !state.page && data && el('input', { type: 'search', 'data-key': 'search', placeholder: tr('搜索任务、项目或编号', 'Search tasks, projects or IDs'),
        'aria-label': tr('搜索', 'Search'), value: query, oninput: event => {
          query = event.target.value
          document.getElementById('results').replaceChildren(...drawn(dashboard()))
        } }),
      !state.demo && tauri && button('refresh', refreshing ? tr('读取中…', 'Reading…') : w.refresh, refresh, { disabled: refreshing })),
    state.demo && guide(),
    !state.demo && state.problem && trouble(),
    !data && !state.problem && state.page !== PHONES && el('section', { class: 'loading', role: 'status' },
      el('h2', {}, slow ? tr('读取时间较长', 'Still reading') : tr('正在读取本机任务', 'Reading local tasks')),
      el('p', { class: 'dim' }, tr('正在汇总各项目的任务和审批请求。你可以先浏览示例，读取会在后台继续。', 'Collecting tasks and requests across projects. Explore the example while this finishes.')),
      button('preview', w.example, example), el('div', { class: 'skeleton' })),
    state.page === PHONES ? phonesPage() : data && (task ? detail(task) : el('div', { id: 'results' }, dashboard())),
  ]
}

function dashboard() {
  const w = words()
  const data = board()
  const [requests, open, closed, asks] = [data.requests, data.open, data.closed, data.asks].map(rows => matching(rows, query))
  const blocked = open.filter(task => task.blocked)
  const all = section === 'overview'
  const metric = (key, label, count) => button('count-' + key, [el('span', {}, label), el('strong', {}, count)], () => select(key))
  const group = (title, rows, content, key) => rows.length > 0 && el('section', {},
    el('h2', {}, title, el('small', {}, rows.length),
      all && key && rows.length > 6 && button('more-' + key, tr('查看全部 →', 'View all →'), () => select(key))), content)
  const limit = list => all && !query ? list.slice(0, 6) : list
  const work = section === 'closed' ? closed : open
  const items = [
    all && !query && el('div', { class: 'metrics' },
      metric('waiting', tr('待我处理', 'Needs me'), waiting(data)),
      metric('open', tr('进行中', 'Open tasks'), data.open.length),
      metric('closed', tr('最近结束', 'Recently closed'), data.closed.length)),
    (all || section === 'waiting') && group(tr('审批请求', 'Approvals'), requests, [limit(requests).map(requestCard), allowBox()], 'waiting'),
    (all || section === 'waiting') && group(tr('受阻任务', 'Blocked tasks'), blocked, limit(blocked).map(blockedCard), 'waiting'),
    section !== 'waiting' && group(section === 'closed' ? w.recent : w.work, work,
      el('ul', { class: 'tasks' }, limit(work).map(taskRow)), section === 'closed' ? 'closed' : 'open'),
    all && group(w.others, asks, el('ul', { class: 'plain' }, asks.map(one => el('li', {}, dot(one.what, one.who))))),
    all && (query || !open.length) && group(w.recent, closed, el('ul', { class: 'tasks' }, limit(closed).map(taskRow)), 'closed'),
  ]
  if (!items.slice(1).some(Boolean)) items.push(el('section', { class: 'empty' },
    el('h2', {}, query ? tr('没有匹配的记录', 'No matches') : section === 'waiting' ? w.nothing : section === 'closed' ? tr('暂无已结束任务', 'No closed tasks') : w.noWork),
    query ? button('clear', tr('清空搜索', 'Clear search'), () => { query = ''; draw() }) :
      all && !state.demo && [el('p', {}, tr('在项目中创建的 Harness 任务会自动出现在这里。', 'Tasks created in your Harness projects will appear here.')), button('start-demo', w.example, example)]))
  return items
}

function draw() {
  const w = words()
  const held = document.activeElement?.dataset?.key
  const caret = document.activeElement?.selectionStart
  // What the person unfolded and scrolled to, on this page only.
  const view = document.getElementById('view')
  const page = `${state.demo ? state.frame : ''} ${state.page}`
  const kept = view.dataset.page === page ? [...view.querySelectorAll('details[data-key], pre[data-key]')].map(node => [node.dataset.key, node.open, node.scrollTop]) : []
  view.dataset.page = page
  document.documentElement.lang = state.lang
  const task = state.page && board() && [...board().open, ...board().closed].find(task => task.id === state.page)
  if (!onPhone) {
    document.body.classList.add('desktop')
    document.getElementById('bar').replaceChildren(...drawn(navigation()))
    view.replaceChildren(...drawn(workspace(task)))
  } else {
    document.getElementById('bar').replaceChildren(...drawn([
      task || state.page === PHONES ? button('back', `← ${w.back}`, () => go(null)) : el('strong', {}, w.board),
      el('span', { class: 'dim' }, state.demo ? '' : dot(board()?.engineer.name, state.readAt && w.readAt(new Date(state.readAt).toLocaleTimeString(state.lang)))),
      !onPhone && exampleButton(),
      state.demo && tauri && button('leave', w.leave, () => { state.demo = null; forget(); state.page = null; draw() }),
      tauri && !state.demo && button('refresh', w.refresh, refresh),
      tauri && !state.demo && !onPhone && state.page !== PHONES && button('phones', w.phones.open, () => go(PHONES)),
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
  // A redraw must not take the keyboard away from the person.
  if (held) find(held)?.focus({ preventScroll: true })
  if (caret !== undefined) find(held)?.setSelectionRange?.(caret, caret)
}

document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && state.page) go(null)
})

if (tauri) {
  await tauri.event.listen('board', event => receive(event.payload))
  await tauri.event.listen('phones', event => { state.phones = event.payload; draw() })
  await tauri.event.listen('task', event => { if (state.demo) forget(); state.demo = null; go(event.payload) })
  draw()
  await refresh()
  // Time left goes on while nothing else changes; not under a selection the person is making.
  setInterval(() => {
    if (state.page === PHONES) phones() // A code runs out by itself.
    else if (getSelection().isCollapsed) draw()
  }, 60_000)
} else {
  await example()
}
