import assert from 'node:assert/strict'
import { test } from 'node:test'
import { acceptPanel } from './accept.js'

const manual = { id: 'D1', text: 'Finance saw it', source: 'task', status: 'fail', evidence: '', why: '', waived_until: '', detail: '', act: { kind: 'manual', waive: true } }
const command = { id: 'D2', text: 'Tests pass', source: 'task', status: 'fail', evidence: '', why: '', waived_until: '', detail: 'not run on this tree yet', act: { kind: 'command', check: 'make test', waive: true } }
const unchecked = { id: 'D3', text: 'Docs are current', source: 'task', status: 'unchecked', evidence: '', why: '', waived_until: '', detail: '', act: { kind: 'manual', waive: true } }
const passed = { id: 'D4', text: 'Already done', source: 'task', status: 'pass', evidence: '', why: '', waived_until: '', detail: '', act: { kind: 'manual', waive: true } }

function task(items, more = {}) {
  const acceptance = {
    tree: 'same',
    items,
    accept: { revision: 'seen-revision', missing: false, branch: 'main', handoff: [] },
    ...more.acceptance,
  }
  return { id: 'T-1', title: 'Add retry', root: '/work', branch: 'main', state: 'active', closed: null, ...more, acceptance }
}

function fixture(options = {}) {
  const calls = []
  const said = []
  const settled = []
  const drafts = []
  let drawCalls = 0
  let context = {
    demo: Boolean(options.demo),
    board: options.board ?? { channels: ['desktop'], requests: [] },
    stale: false,
    pretend: 'example',
    staleText: 'Showing the last board that could be read.',
    orca: options.orca ?? { draft: (task, text) => drafts.push([task, text]) },
  }
  const make = (tag, props = {}, ...children) => ({
    tag, props,
    disabled: Boolean(props.disabled),
    children: children.flat(Infinity).filter(v => v || v === 0),
    events: {},
    addEventListener(name, fn) { this.events[name] = fn },
    showModal() { this.open = true },
    close() { this.open = false; this.events.close?.() },
    replaceChildren(...nodes) { this.children = nodes },
    focus() { this.focused = true },
  })
  const button = (key, label, onclick, props = {}) => make('button', { 'data-key': key, onclick, ...props }, label)
  let modal
  const appended = []
  const previousDocument = globalThis.document
  const previousConfirm = globalThis.confirm
  globalThis.document = {
    body: { append(node) { appended.push(node) } },
    documentElement: { hasAttribute: () => Boolean(options.orcaSandbox) },
  }
  globalThis.confirm = () => options.confirm ?? true
  const panel = acceptPanel({
    el: make, button,
    tr: (zh, en) => options.lang === 'zh' ? zh : en,
    icon: () => make('span'),
    invoke: async (cmd, args) => {
      calls.push({ cmd, args })
      if (options.invoke) return options.invoke(cmd, args)
      return { ok: true, text: '' }
    },
    draw: () => { drawCalls++ },
    say: text => said.push(text),
    wrong: error => String(error?.text ?? error),
    context: () => context,
    settled: async (id, closed) => { settled.push([id, closed]) },
    review: id => { calls.push({ cmd: 'review', id }) },
    refresh: async () => { calls.push({ cmd: 'refresh' }) },
  })
  modal = appended[0]
  function cleanup() {
    globalThis.document = previousDocument
    globalThis.confirm = previousConfirm
  }
  return {
    panel, modal, calls, said, settled, drafts, appended,
    get drawCalls() { return drawCalls },
    setContext(next) { context = { ...context, ...next } },
    cleanup,
  }
}

function nodes(root) {
  if (!root || typeof root === 'string') return []
  return [root, ...(root.children || []).flatMap(nodes)]
}
function find(root, key) {
  return nodes(root).find(node => node.props?.['data-key'] === key)
}
function byTag(root, tag) {
  return nodes(root).find(node => node.tag === tag)
}
function buttons(row, key) {
  return (row?.buttons || []).find(node => node.props?.['data-key'] === key)
}
function text(root) {
  if (root == null || root === false) return ''
  if (typeof root === 'string' || typeof root === 'number') return String(root)
  if (Array.isArray(root)) return root.map(text).join(' ')
  return (root.children || []).map(text).join(' ')
}
function type(field, value) {
  field.value = value
  field.events.input?.()
}

test('without a registered desktop channel items offer no actions and the bar says how to enable it', async () => {
  const f = fixture({ board: { channels: [], requests: [] } })
  try {
    const t = task([manual, command])
    const row = f.panel.item(t, manual)
    assert.equal(row, null, 'no confirm or waive button is rendered')
    const commandRow = f.panel.item(t, command)
    assert.equal(buttons(commandRow, 'confirm-D2'), undefined, 'a command item offers no confirm button')
    const bar = f.panel.bar(t)
    assert.equal(find(bar, 'accept-allow').children.join(''), 'harness auth channel desktop')
    assert.ok(find(bar, 'accept-enable'), 'the enable button is offered')
    for (const key of ['accept-check', 'accept-handoff', 'accept-done', 'accept-agent']) {
      assert.equal(find(bar, key), undefined, `${key} must not be shown`)
    }
    await find(bar, 'accept-enable').props.onclick()
    assert.deepEqual(f.calls.map(call => call.cmd), ['setup_approvals', 'refresh'])
    assert.equal(f.calls.some(call => call.cmd === 'accept'), false)
  } finally { f.cleanup() }
})

test('another registered channel is not the desktop channel', () => {
  const f = fixture({ board: { channels: ['phone'], requests: [] } })
  try {
    const bar = f.panel.bar(task([manual]))
    assert.ok(find(bar, 'accept-allow'), 'the phone channel does not unlock desktop actions')
    assert.equal(find(bar, 'accept-done'), undefined)
  } finally { f.cleanup() }
})

test('a manual item is confirmed through dod attest with the revision shown, and waive requires a reason', async () => {
  const f = fixture()
  try {
    const t = task([manual])
    const row = f.panel.item(t, manual)
    assert.ok(buttons(row, 'confirm-D1'))
    assert.ok(buttons(row, 'waive-D1'))

    await buttons(row, 'confirm-D1').props.onclick()
    assert.equal(f.modal.open, true)
    const field = byTag(f.modal, 'textarea')
    type(field, 'Checked the receipt totals')
    await find(f.modal, 'accept-submit').props.onclick()
    assert.equal(f.modal.open, false)
    assert.deepEqual(f.calls[0], { cmd: 'accept', args: { step: { id: 'T-1', revision: 'seen-revision', action: 'attest', item: 'D1', text: 'Checked the receipt totals', review: '' } } })
    assert.deepEqual(f.settled, [['T-1', false]])
    assert.match(f.said.at(-1), /Confirmed/)

    await buttons(row, 'waive-D1').props.onclick()
    let submit = find(f.modal, 'accept-submit')
    assert.equal(submit.disabled, true, 'an empty waiver reason cannot be submitted')
    type(byTag(f.modal, 'textarea'), 'Not this release')
    submit = find(f.modal, 'accept-submit')
    assert.equal(submit.disabled, false)
    await submit.props.onclick()
    const step = f.calls.at(-1).args.step
    assert.deepEqual(step, { id: 'T-1', revision: 'seen-revision', action: 'waive', item: 'D1', text: 'Not this release', review: '' })
    assert.match(f.said.at(-1), /Waived/)
  } finally { f.cleanup() }
})

test('a check-command item cannot be confirmed by hand and shows its command instead', async () => {
  const f = fixture()
  try {
    const t = task([command])
    const row = f.panel.item(t, command)
    assert.equal(buttons(row, 'confirm-D2'), undefined, 'confirm is never offered for a command item')
    assert.ok(buttons(row, 'waive-D2'))
    assert.ok(text(row.notes).includes('make test'))
  } finally { f.cleanup() }
})

test('run checks sends one check with the shown revision and reports a still-open verdict', async () => {
  const f = fixture({ invoke: async (cmd, args) => args.step.action === 'check' ? { ok: false, text: '' } : { ok: true, text: '' } })
  try {
    const t = task([manual, command])
    const bar = f.panel.bar(t)
    await find(bar, 'accept-check').props.onclick()
    assert.deepEqual(f.calls[0], { cmd: 'accept', args: { step: { id: 'T-1', revision: 'seen-revision', action: 'check' } } })
    assert.match(f.said.at(-1), /still open/)
    assert.deepEqual(f.settled, [['T-1', false]])
  } finally { f.cleanup() }
})

test('accept and close is disabled until every check holds, then runs done with a fitting summary', async () => {
  const f = fixture()
  try {
    const open = task([manual, command])
    assert.equal(find(f.panel.bar(open), 'accept-done').disabled, true, 'open checks block closing')
    const changed = task([manual], { acceptance: { tree: 'changed' } })
    assert.equal(find(f.panel.bar(changed), 'accept-done').disabled, true, 'a changed tree blocks closing')
    const handoff = task([manual], { acceptance: { tree: 'same', items: [manual], accept: { revision: 'seen-revision', missing: false, branch: 'main', handoff: ['missing handoff'] } } })
    assert.equal(find(f.panel.bar(handoff), 'accept-done').disabled, true, 'an owed handoff blocks closing')
    const ready = task([passed, { ...manual, status: 'waived', why: 'Not this release' }])
    const done = find(f.panel.bar(ready), 'accept-done')
    assert.equal(done.disabled, false)

    await done.props.onclick()
    let submit = find(f.modal, 'accept-submit')
    type(byTag(f.modal, 'textarea'), 'done')
    submit = find(f.modal, 'accept-submit')
    assert.equal(submit.disabled, true, 'a short outcome is refused')
    type(byTag(f.modal, 'textarea'), 'The client retries three times')
    submit = find(f.modal, 'accept-submit')
    assert.equal(submit.disabled, false)
    await submit.props.onclick()
    assert.deepEqual(f.calls.at(-1).args.step, { id: 'T-1', revision: 'seen-revision', action: 'done', item: '', text: 'The client retries three times', review: '' })
    assert.deepEqual(f.settled.at(-1), ['T-1', true])
    assert.match(f.said.at(-1), /accepted and closed/)
  } finally { f.cleanup() }
})

test('a refused done shows the CLI outcome instead of claiming the task closed', async () => {
  const f = fixture({ invoke: async () => ({ ok: false, text: 'Not done: 1 item(s) open. Nothing was closed.' }) })
  try {
    const ready = task([passed])
    await find(f.panel.bar(ready), 'accept-done').props.onclick()
    type(byTag(f.modal, 'textarea'), 'The client retries three times')
    await find(f.modal, 'accept-submit').props.onclick()
    assert.match(text(f.panel.bar(ready)), /Not done: 1 item\(s\) open/)
    assert.deepEqual(f.settled.at(-1), ['T-1', false])
    assert.equal(f.said.some(line => /accepted and closed/.test(line)), false)
  } finally { f.cleanup() }
})

test('a task changed since it was shown shows the refusal and asks the user to refresh', async () => {
  const f = fixture({
    invoke: async () => { throw { kind: 'failed', text: 'This task or its code changed since it was shown. Refresh and read it again.' } },
  })
  try {
    const t = task([manual])
    await find(f.panel.bar(t), 'accept-check').props.onclick()
    assert.match(text(f.panel.bar(t)), /changed since it was shown\. Refresh and read it again/)
    assert.deepEqual(f.settled, [['T-1', false]])
  } finally { f.cleanup() }
})

test('ask agent fills an Orca draft with every unpassed item and never sends', async () => {
  const f = fixture()
  try {
    const t = task([passed, manual, command, unchecked])
    const bar = f.panel.bar(t)
    await find(bar, 'accept-agent').props.onclick()
    assert.equal(f.drafts.length, 1)
    const [draftTask, body] = f.drafts[0]
    assert.equal(draftTask.id, 'T-1')
    for (const line of ['D1 Finance saw it', 'D2 Tests pass', 'D3 Docs are current']) assert.ok(body.includes(line), line)
    assert.equal(body.includes('D4'), false, 'a passed item is not sent to the agent')
    assert.match(body, /Do not approve or publish for me/)
    assert.equal(f.calls.filter(call => call.cmd === 'accept').length, 0, 'no acceptance command runs')
  } finally { f.cleanup() }
})

test('handoff and checkpoint through the bar carry the shown revision', async () => {
  const f = fixture()
  try {
    const t = task([manual])
    await find(f.panel.bar(t), 'accept-handoff').props.onclick()
    type(byTag(f.modal, 'textarea'), 'Retry is half in; next step is the client')
    await find(f.modal, 'accept-submit').props.onclick()
    assert.deepEqual(f.calls.at(-1).args.step, { id: 'T-1', revision: 'seen-revision', action: 'checkpoint', item: '', text: 'Retry is half in; next step is the client', review: '' })
  } finally { f.cleanup() }
})

test('a stale board disables actions until it is refreshed', async () => {
  const f = fixture()
  try {
    const t = task([manual])
    f.setContext({ stale: true })
    const row = f.panel.item(t, manual)
    assert.equal(buttons(row, 'confirm-D1').disabled, true)
    assert.equal(buttons(row, 'waive-D1').disabled, true)
    const bar = f.panel.bar(t)
    for (const key of ['accept-check', 'accept-handoff', 'accept-done']) assert.equal(find(bar, key).disabled, true, key)
    await find(bar, 'accept-check').props.onclick()
    assert.equal(f.calls.some(call => call.cmd === 'accept'), false)
    assert.equal(f.said.at(-1), 'Showing the last board that could be read.')
  } finally { f.cleanup() }
})

test('a missing task folder is named instead of offering actions', () => {
  const f = fixture()
  try {
    const t = task([manual], { acceptance: { tree: 'same', items: [manual], accept: { revision: '', missing: true, branch: 'main', handoff: [] } } })
    const bar = f.panel.bar(t)
    assert.match(text(bar), /folder is missing/)
    assert.equal(find(bar, 'accept-check'), undefined)
  } finally { f.cleanup() }
})
