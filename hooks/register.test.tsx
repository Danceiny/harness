import { expect, mock, test } from 'claude-code/testing'

const SURFACES = ['terminal', 'desktop', 'vscode', 'mobile'] as const
const PANE = {
  plugin: 'harness',
  component: 'Pane',
  requestId: 'harness',
  props: { title: 'Harness', isFocused: false, bodyColumns: 60, placement: 'dock', scroll: { offset: 0, bodyRows: 40 }, view: {} },
} as const
const BAND = { hasSurvey: false, bodyColumns: 100 }
const REQUEST = { id: 'R-20261223-a32459', what: 'force-push main', reason: 'History is rewritten', command: 'git push --force' }

const item = (id: string, text: string, status: string, why = '') => ({ id, text, status, why })
const task = (tree: string, items: unknown[], more = {}) => ({
  id: 'T-1', title: 'Add retry', state: 'active', root: '/repo', in_hand: true, deadline: null, blocked: null,
  acceptance: { tree, items }, ...more,
})

type World = { open?: unknown[]; requests?: unknown[]; everywhere?: unknown[]; ran?: unknown; adopted?: boolean; draft?: string }

/** What stands for the engine beneath the plugin, answering as the CLI would. */
function world($: any, on: any, given: World) {
  const calls: string[][] = []
  const filled: string[] = []
  const clock = mock.clock(on, { now: Date.parse('2026-12-23T12:00:00Z') })
  on('session.cwd', () => ({ value: '/repo/src' }))
  on('fs.stat', (_: any, e: any) => ({ value: { kind: 'dir', size: 0, mtimeMs: 0, isLink: false, realPath: e.path } }))
  on('fs.exists', (_: any, e: any) => ({ value: given.adopted !== false && e.path === '/repo/.harness/project.toml' }))
  on('process.run', (_: any, e: any) => {
    calls.push(e.argv.slice(1))
    if (given.ran) return { value: given.ran }
    const requests = given.requests ?? []
    const answer =
      e.argv[1] === 'board'
        ? { schema: 'harness.board/v1', open: given.open ?? [], requests: given.everywhere ?? requests }
        : { schema: 'harness.auth.requests/v1', requests }
    return { value: { exitCode: 0, stdout: JSON.stringify(answer), stderr: '', isStdoutTruncated: false, isStderrTruncated: false } }
  })
  on('command.register', () => ({ value: { command: 'harness-board' } }))
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('prompt.read', () => ({ value: { text: given.draft ?? '', cursor: 0 } }))
  on('prompt.fill', (_: any, e: any) => {
    filled.push(e.text)
    return { isFilled: true }
  })
  return { calls, filled, clock }
}

const show = ($: any) => $.command.run({ command: 'harness-board' })

async function words(ui: any): Promise<string> {
  return (await ui.findAll({ type: 'Text' })).map((one: any) => one.text).join('\n')
}

test('the panel names what is open, on every surface', async ($, on) => {
  const { calls } = world($, on, {
    open: [task('same', [item('verify', 'Verification passes', 'pass'), item('D1', 'Idempotency reviewed', 'fail'), item('D2', 'Load test', 'waived', 'next release')])],
  })
  await show($)
  for (const surface of SURFACES) {
    const ui = await $.ui.mount({ ...PANE, surface })
    const text = await words(ui)
    expect(text).toMatch(/1 of 3 open at the last check/)
    expect(text).toMatch(/✗ Idempotency reviewed/)
    expect(text).toMatch(/✓ Verification passes/)
    expect(text).toMatch(/waived: next release/)
    await ui.unmount()
  }
  expect(calls).toEqual([['board', '--json'], ['auth', 'list', '--json'],
    ['telemetry', 'surface', '--action', 'plugin_open', '--result', 'success']])
})

test('a pass on an older tree is not shown as a pass', async ($, on) => {
  world($, on, { open: [task('changed', [item('verify', 'Verification passes', 'pass')])] })
  await show($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  const text = await words(ui)
  expect(text).toMatch(/code changed since the last check/)
  expect(text).toMatch(/passed before the last change/)
  expect(text.includes('✓')).toBe(false)
  await ui.unmount()
})

test('approving is the human sending a message, never the button', async ($, on) => {
  const { calls, filled } = world($, on, { requests: [REQUEST], everywhere: [REQUEST, { ...REQUEST, id: 'R-2' }] })
  await show($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  expect(await words(ui)).toMatch(/1 more waiting in other projects/)
  await ui.press({ key: `draft-${REQUEST.id}` })
  expect(filled).toEqual([`approve ${REQUEST.id} once`])
  expect(await words(ui)).toMatch(/Nothing is approved yet/)
  expect(calls.some(argv => argv.includes('approve'))).toBe(false)
  await ui.unmount()
})

test('a draft the person is writing is left alone', async ($, on) => {
  const { filled } = world($, on, { requests: [REQUEST], draft: 'half a thought' })
  await show($)
  const ui = await $.ui.mount({ ...PANE, surface: 'desktop' })
  await ui.press({ key: `draft-${REQUEST.id}` })
  expect(filled).toEqual([])
  expect(await words(ui)).toMatch(/Send or clear the text/)
  await ui.unmount()
})

test('the line above the prompt leaves once nothing is open', async ($, on) => {
  const given: World = { open: [task('same', [item('D1', 'Reviewed', 'fail')], { deadline: '2026-12-23T14:10:00Z' })], requests: [REQUEST] }
  const { clock } = world($, on, given)
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  on('ui.render', ($: any, e: any) => {
    const { Text } = $.ui.resolve(e)
    return <Text>engine</Text>
  })
  await $.session.start({ cwd: '/repo/src', surface: 'terminal', isInteractive: true })
  await show($)
  const band = async () => {
    const ui = await $.ui.mount({ plugin: 'harness', component: 'AbovePrompt', surface: 'terminal', props: BAND } as any)
    const text = await words(ui)
    await ui.unmount()
    return text
  }
  expect(await band()).toMatch(/1 waiting for you · Add retry · 1 of 1 open at the last check · due in 2h10m/)

  given.open = [task('same', [item('D1', 'Reviewed', 'pass')])]
  given.requests = []
  await clock.advance(60_000)
  await show($)
  expect(await band()).toBe('engine')
})

test('a repository without harness costs nothing', async ($, on) => {
  const { calls } = world($, on, { adopted: false })
  const { text } = await show($)
  expect(text).toMatch(/harness init/)
  expect(calls).toEqual([])
})

for (const [name, ran, said] of [
  ['no CLI', { exitCode: 0, stdout: '', stderr: 'not installed' }, /is not installed.*install\.sh/],
  ['an old CLI', { exitCode: 2, stdout: '', stderr: "error: unexpected argument '--json' found" }, /newer harness CLI/],
  ['another version', { exitCode: 0, stdout: '{"schema":"harness.board/v9"}', stderr: '' }, /different versions/],
  ['a damaged record', { exitCode: 1, stdout: '', stderr: 'harness: task.json is not valid JSON' }, /not valid JSON/],
] as const) {
  test(`${name} is said, and is not an empty board`, async ($, on) => {
    world($, on, { ran: { ...ran, isStdoutTruncated: false, isStderrTruncated: false } })
    await show($)
    const ui = await $.ui.mount({ ...PANE, surface: 'terminal' })
    expect(await words(ui)).toMatch(said)
    await ui.unmount()
  })
}
