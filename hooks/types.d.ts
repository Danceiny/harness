/** One acceptance item, as `harness board --json` gives it. */
export type Item = { id: string; text: string; status: string; why: string }

export type TaskView = {
  id: string
  title: string
  state: string
  deadline: string | null
  need: string
  /** What the verdicts are worth now: same, changed, unknown, unchecked. */
  tree: string
  items: Item[]
}

export type RequestView = { id: string; what: string; reason: string; command: string }

/** What the last read of the CLI came to. */
export type View =
  | { kind: 'quiet' }
  | { kind: 'problem'; text: string }
  | { kind: 'ready'; task: TaskView | null; requests: RequestView[]; elsewhere: number }

declare module 'claude-code' {
  interface PluginState {
    harness: { view: Shaped<View>; note: string }
  }
}
