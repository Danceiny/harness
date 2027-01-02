// This entry must not depend on the workbench module graph. It can still
// explain a missing module, a slow IPC handshake or a rejected first render.
const shell = document.getElementById('startup')
const status = document.getElementById('startup-status')
const zh = navigator.language.startsWith('zh')
function metric(stage) {
  if (!window.__TAURI__?.phone) window.__TAURI__?.core?.invoke('startup_metric', {stage}).catch(() => {})
}
for (const [event, stage] of [['harness-snapshot','snapshot'], ['harness-ready','interactive']]) {
  window.addEventListener(event, () => metric(stage), {once:true})
}
const timer = setTimeout(() => {
  if (!shell.isConnected) return
  metric('slow')
  status.textContent = zh ? '启动较慢，可以继续等待或重新加载。' : 'Still starting. Wait or reload the window.'
  shell.classList.add('delayed')
}, 8000)

function failed() {
  metric('module_error')
  clearTimeout(timer)
  if (!shell.isConnected) return
  shell.classList.add('delayed')
  status.textContent = zh ? '工作区加载失败，请重新加载。' : 'Workspace failed to load. Please reload.'
}

// Give the skeleton its own frame before removing the AppKit cover. No
// dependency on the CLI, task count, network, or module initialization.
if (window.__TAURI__?.core && !window.__TAURI__.phone) {
  // WebKit may suspend animation frames for an occluded window.
  let sent = false
  function handoff(source) {
    if (sent) return
    sent = true
    metric(source)
    window.__TAURI__.core.invoke('startup_painted').catch(() => { sent = false })
  }
  requestAnimationFrame(() => requestAnimationFrame(() => handoff('frame')))
  setTimeout(() => handoff('timer'), 750)
}
if (location.protocol === 'tauri:' && !window.__TAURI__) {
  failed()
} else {
  import('./app.js').then(() => clearTimeout(timer), failed)
}
