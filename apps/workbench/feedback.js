// Temporary notices replace one another. Only an explicit dismissal removes an error.
export function feedback(render, clock = globalThis) {
  const errors = []
  let temporary, timer
  function paint() {
    const current = temporary ?? errors.at(-1)
    render(current?.text ?? '', current?.kind ?? '', errors.length - Number(current?.kind === 'error'))
  }
  function cancel() {
    clock.clearTimeout(timer)
    temporary = undefined
  }
  function show(text, kind = 'info') {
    cancel()
    if (text) {
      const notice = {text, kind}
      if (kind === 'error') errors.push(notice)
      else {
        temporary = notice
        timer = clock.setTimeout(() => {
          if (temporary === notice) dismiss()
        }, kind === 'success' ? 3000 : 5000)
      }
    }
    paint()
  }
  function dismiss() {
    if (temporary) cancel()
    else errors.pop()
    paint()
  }
  function reset() {
    errors.length = 0
    show('')
  }
  return {show, dismiss, reset}
}
