// The cache can only decorate the placeholder. It never becomes state.board,
// a selection, or a source of actions, even when the first live read fails.
export async function showSnapshot(invoke, shell, lang) {
  const summary = await invoke('startup_snapshot').catch(() => null)
  if (!summary || !shell?.isConnected) return false
  const {at,open,blocked,closed} = summary
  if (![at,open,blocked,closed].every(n=>Number.isSafeInteger(n) && n>=0) || blocked>open) return false
  const age = Date.now() - at*1000
  if (age<0 || age>86400000) return false
  const anchor = shell.querySelector('section > div')
  if (!anchor) return false
  const time = new Date(at*1000).toLocaleString(lang,{dateStyle:'short',timeStyle:'short'})
  const note = shell.ownerDocument.createElement('p')
  note.setAttribute('role','status')
  note.textContent = lang==='zh'
    ? `上次同步 ${time}（只读） · 未结束 ${open} 项，其中 ${blocked} 项受阻 · 已结束 ${closed} 项`
    : `Last sync ${time} (read only) · ${open} open, including ${blocked} blocked · ${closed} closed`
  anchor.before(note)
  return true
}
