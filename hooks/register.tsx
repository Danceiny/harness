// The Claude Code panel: what waits for the human, and what "done" still lacks. It reads the CLI's
// versioned JSON and decides nothing. A process started here descends from Claude Code, so harness
// would refuse an approval from it, rightly: the button only drafts the message, the human sends it.
import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import type { Item, RequestView, TaskView, View } from './types'

const PANE = 'harness'
const INSTALL = 'curl -fsSL https://raw.githubusercontent.com/Danceiny/harness/main/install.sh | sh -s -- --no-integrate'
const view = atom({ plugin: 'harness', key: 'view' } as const, { kind: 'quiet' }, { shape: 'view-1' })
const note = atom({ plugin: 'harness', key: 'note' } as const, '')

type Json = Record<string, any>

/** The adopted checkout the session is in, every link followed, or undefined: then all of this is silent. */
async function adopted($: EngineInterface): Promise<string | undefined> {
  const cwd = await $.session.cwd()
  let at: string | undefined = (await $.fs.stat(cwd, { resolve: true })).realPath ?? cwd
  while (at) {
    if (await $.fs.exists(`${at}/.harness/project.toml`)) return at
    at = at.slice(0, at.lastIndexOf('/'))
  }
  return undefined
}

async function ask($: EngineInterface, root: string, args: string[], schema: string): Promise<Json> {
  const ran = await $.process.run([`${$.plugin.root}/bin/harness`, ...args], { cwd: root })
  // The launcher finds no binary: it says so on stderr and exits 0, as hooks need it to.
  if (ran.exitCode === 0 && ran.stdout.trim() === '') {
    throw new Error(`The harness CLI is not installed. Run in a terminal: ${INSTALL}`)
  }
  if (ran.exitCode !== 0) {
    if (ran.stderr.includes("unexpected argument '--json'")) {
      throw new Error('This panel needs a newer harness CLI. Run in a terminal: harness self update')
    }
    throw new Error(ran.stderr.trim().slice(0, 300) || `harness ended with exit ${ran.exitCode}`)
  }
  if (ran.isStdoutTruncated) throw new Error('harness answered with more than the panel can read')
  const answer: Json = JSON.parse(ran.stdout)
  if (answer.schema !== schema) throw new Error('This panel and the harness CLI are of different versions. Update both.')
  return answer
}

function taskView(task: Json): TaskView {
  return {
    id: task.id,
    title: task.title,
    state: task.state,
    deadline: task.deadline ?? null,
    need: task.blocked?.need ?? '',
    tree: task.acceptance.tree,
    items: task.acceptance.items.map((item: Json): Item => ({
      id: item.id,
      text: item.text,
      status: item.status,
      why: item.why,
    })),
  }
}

async function look($: EngineInterface): Promise<View> {
  const root = await adopted($)
  if (root === undefined) return { kind: 'quiet' }
  try {
    const [board, auth] = await Promise.all([
      ask($, root, ['board', '--json'], 'harness.board/v1'),
      ask($, root, ['auth', 'list', '--json'], 'harness.auth.requests/v1'),
    ])
    // A task may span repositories: its root is then above this one. The nearest root is ours.
    const mine = board.open
      .filter((task: Json) => task.in_hand && task.root && (root === task.root || root.startsWith(`${task.root}/`)))
      .sort((a: Json, b: Json) => b.root.length - a.root.length)[0]
    const requests: RequestView[] = auth.requests.map((one: Json) => ({
      id: one.id,
      what: one.what,
      reason: one.reason || `This cannot be undone (${one.scenario}).`,
      command: one.command,
    }))
    return {
      kind: 'ready',
      task: mine ? taskView(mine) : null,
      requests,
      elsewhere: Math.max(0, board.requests.length - requests.length),
    }
  } catch (error) {
    return { kind: 'problem', text: error instanceof Error ? error.message : String(error) }
  }
}

const isOpen = (item: Item) => item.status === 'fail' || item.status === 'unchecked'

function due(deadline: string | null, now: number): string {
  if (!deadline) return ''
  const minutes = Math.round((Date.parse(deadline) - now) / 60_000)
  if (Number.isNaN(minutes)) return ''
  const size = Math.abs(minutes)
  const text =
    size < 60 ? `${size}m` : size < 2880 ? `${Math.floor(size / 60)}h${size % 60 ? `${size % 60}m` : ''}` : `${Math.floor(size / 1440)}d`
  return minutes < 0 ? `overdue by ${text}` : `due in ${text}`
}

/** One line on where acceptance stands. It never calls a pass on another tree a pass. */
function standing(task: TaskView): string {
  const open = task.items.filter(isOpen).length
  if (task.tree === 'unchecked') return 'not checked yet'
  if (task.tree === 'changed') return `code changed since the last check${open ? `, ${open} open then` : ''}`
  if (task.tree === 'unknown') return 'cannot tell whether the last check still holds'
  return open ? `${open} of ${task.items.length} open at the last check` : 'nothing open at the last check'
}

function mark(item: Item, tree: string): { sign: string; color?: string; text: string } {
  switch (item.status) {
    case 'pass':
      return tree === 'same' ? { sign: '✓', color: 'success', text: '' } : { sign: '?', text: 'passed before the last change' }
    case 'fail':
      return { sign: '✗', color: 'error', text: '' }
    case 'waived':
      return { sign: '!', color: 'warning', text: `waived${item.why ? `: ${item.why}` : ''}` }
    case 'skip':
      return { sign: '–', text: 'skipped' }
    default:
      return { sign: '·', text: 'not checked yet' }
  }
}

let running: Promise<void> | undefined
let isAskedAgain = false

// One read at a time; what changed during it is read once more, not once per change.
function refresh($: EngineInterface): Promise<void> {
  if (running) {
    isAskedAgain = true
    return running
  }
  running = (async () => {
    do {
      isAskedAgain = false
      const seen = await look($)
      await update($, view, () => seen)
    } while (isAskedAgain)
  })().finally(() => {
    running = undefined
  })
  return running
}
// Behind a turn or a tool call: neither waits for it, and neither fails with it.
function refreshBehind($: EngineInterface): void {
  void refresh($).catch(() => undefined)
}

// Only explicit panel actions. Session starts, background reads and renders
// must never be mistaken for engagement. No task or request data goes to the CLI.
async function count($: EngineInterface, action: 'open' | 'refresh' | 'draft', ok: boolean) {
  try {
    const cwd = await adopted($)
    if (cwd) await $.process.run([`${$.plugin.root}/bin/harness`, 'telemetry', 'surface',
      '--action', 'plugin_' + action, '--result', ok ? 'success' : 'failure'], { cwd })
  } catch { /* Optional local statistics cannot interrupt the panel. */ }
}

async function openPanel($: EngineInterface) {
  let ok = false
  try {
    const pane = await $.ui.open({ id: PANE, title: 'Harness', focus: true })
    ok = pane.isPlaced
    return pane
  } finally { await count($, 'open', ok) }
}

async function draft($: EngineInterface, id: string) {
  if (!/^R-[\w-]+$/.test(id)) return
  // Harness counts an approval only when it is a message of its own.
  if ((await $.prompt.read()).text.trim() !== '') {
    await count($, 'draft', false)
    await update($, note, () => 'Send or clear the text in the message box first.')
    return
  }
  const filled = await $.prompt.fill({ text: `approve ${id} once` })
  await count($, 'draft', filled.isFilled)
  await update($, note, () =>
    filled.isFilled ? 'Nothing is approved yet. Read the message box and send it to approve.' : `To approve, send this message: approve ${id} once`,
  )
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    const started = await next(e)
    refreshBehind($)
    // For the time left, and for what was done in a terminal meanwhile.
    $.clock.every(60_000, () => refreshBehind($))
    // Not `/harness`: that is the plugin's skill, and the engine refuses the name.
    await $.command.register({ name: 'harness-board', description: 'Show what waits for you and what is not done yet' })
    return started
  })

  // An approval is a message: harness's own prompt hook has recorded it once `next` resolves.
  on('prompt.submit', async ($, e, next) => {
    const sent = await next(e)
    await update($, note, () => '')
    refreshBehind($)
    return sent
  })

  on('turn.complete', async ($, e, next) => {
    refreshBehind($)
    return next(e)
  })

  on('tool.call', { tool: 'Bash' }, async ($, e, next) => {
    const ran = await next(e)
    if (/\bharness\b/.test(String(e.command))) refreshBehind($)
    return ran
  })

  on('command.run', { command: 'harness-board' }, async $ => {
    await update($, note, () => '')
    await refresh($)
    if ((await read($, view)).kind === 'quiet') {
      return { text: 'This repository does not use harness yet. Run `harness init` in a terminal to adopt it.' }
    }
    const opened = await openPanel($)
    return { text: opened.isPlaced ? 'Harness panel opened.' : 'There is no room for the panel here. `harness board` shows the same in a terminal.' }
  })

  on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
    const now = await read($, view)
    if (e.props.hasSurvey || now.kind !== 'ready') return next(e)
    const { task, requests } = now
    const isSettled = !task || (task.tree === 'same' && !task.items.some(isOpen))
    if (isSettled && requests.length === 0) return next(e)

    const { Box, Button, Text } = $.ui.resolve(e)
    const time = task ? due(task.deadline, await $.clock.now()) : ''
    return (
      <Box gap="sm" justifyContent="space-between">
        <Text wrap="truncate">
          {requests.length > 0 && <Text color="warning">{requests.length} waiting for you</Text>}
          {task && !isSettled && (
            <Text dimColor>
              {requests.length > 0 ? ' · ' : ''}
              {[task.title, standing(task), time].filter(Boolean).join(' · ')}
            </Text>
          )}
        </Text>
        <Button key="open" label="Details" onPress={() => void openPanel($)} />
      </Box>
    )
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Button, Text } = $.ui.resolve(e)
    const now = await read($, view)
    const said = await read($, note)
    const again = (
      <Button
        key="refresh"
        label="Refresh"
        onPress={async () => {
          await update($, note, () => '')
          await refresh($)
          await count($, 'refresh', (await read($, view)).kind === 'ready')
        }}
      />
    )
    if (now.kind !== 'ready') {
      return (
        <Box flexDirection="column" gap="sm">
          <Text>{now.kind === 'problem' ? now.text : 'This repository does not use harness yet.'}</Text>
          {again}
        </Box>
      )
    }

    const { task, requests, elsewhere } = now
    const time = task ? due(task.deadline, await $.clock.now()) : ''
    return (
      <Box flexDirection="column" gap="md">
        {requests.length > 0 && (
          <Box flexDirection="column" gap="sm">
            <Text weight="semibold">Waiting for you</Text>
            {requests.map(one => (
              <Box key={one.id} flexDirection="column">
                <Text color="warning">{one.what}</Text>
                {one.reason !== '' && <Text>{one.reason}</Text>}
                {one.command !== '' && one.command !== one.what && <Text mono>{one.command}</Text>}
                <Box gap="sm" justifyContent="space-between">
                  <Text dimColor>{one.id}</Text>
                  <Button key={`draft-${one.id}`} label="Draft approval" onPress={() => draft($, one.id)} />
                </Box>
              </Box>
            ))}
            {said !== '' && <Text>{said}</Text>}
          </Box>
        )}
        {elsewhere > 0 && <Text dimColor>{elsewhere} more waiting in other projects: harness auth list --everywhere</Text>}
        {task ? (
          <Box flexDirection="column" gap="sm">
            <Box flexDirection="column">
              <Text weight="semibold">{task.title}</Text>
              <Text dimColor>{[standing(task), time].filter(Boolean).join(' · ')}</Text>
              {task.need !== '' && <Text color="warning">Blocked, needs: {task.need}</Text>}
            </Box>
            <Box flexDirection="column">
              {[...task.items.filter(isOpen), ...task.items.filter(item => !isOpen(item))].map(item => {
                const { sign, color, text } = mark(item, task.tree)
                return (
                  <Text>
                    <Text color={color}>{sign}</Text> {item.text}
                    {text !== '' && <Text dimColor> ({text})</Text>}
                  </Text>
                )
              })}
            </Box>
          </Box>
        ) : (
          <Text dimColor>No task in hand in this checkout.</Text>
        )}
        {again}
      </Box>
    )
  })
}
