// The desktop window's bridge, spoken by the phone: the pages above it are the same.
{
  const waiting = new Map()
  let last = 0
  const invoke = (command, given = {}) => new Promise((resolve, reject) => {
    waiting.set(++last, { resolve, reject })
    Phone.invoke(last, command, JSON.stringify(given))
  })
  // Called by MainActivity.
  window.answered = (id, ok, value) => {
    const one = waiting.get(id)
    waiting.delete(id)
    one?.[ok ? 'resolve' : 'reject'](value)
  }

  // The computer does not call the phone: while the page is looked at, it asks.
  let reading = false
  async function read(tell) {
    if (reading || document.visibilityState !== 'visible') return
    reading = true
    try {
      tell({ payload: await invoke('board') })
    } finally {
      reading = false
    }
  }
  const listen = async (event, tell) => {
    if (event !== 'board') return
    setInterval(() => read(tell), 15_000)
    document.addEventListener('visibilitychange', () => read(tell))
  }

  window.__TAURI__ = { phone: true, core: { invoke }, event: { listen } }
}
