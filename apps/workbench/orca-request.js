// Only retry when the worker rejected a request before dispatch. A timeout or
// a lost continuation must never submit a write a second time.
let session
function connect(plugin, workspaceId) {
  let receive
  const token = new Promise(resolve => { receive = resolve })
  const subscription = plugin.on('harness.panel', data => {
    if (typeof data?.token === 'string' && data.token) receive(data.token)
  })
  let timer
  return plugin.request('harness.connect', {workspaceId}, {timeoutMs:30000})
    .then(reply => {
      if (!reply?.ok) throw reply?.error || Error('Harness connection failed')
      return Promise.race([token, new Promise((_,reject) => {
        timer = setTimeout(() => reject(Error('Open the Harness panel again.')), 8000)
      })])
    }).finally(() => { clearTimeout(timer); subscription?.dispose?.() })
}

export async function requestWorkbench(command, args, workspaceId) {
  const plugin = window.orca.plugin
  for (let attempt = 0; attempt < 2; attempt++) {
    if (!session || session.workspaceId !== workspaceId || session.plugin !== plugin)
      session = {workspaceId, plugin, connecting:connect(plugin, workspaceId)}
    const active = session
    let token
    try { token = await active.connecting }
    catch (e) { if (active === session) session = undefined; throw e }
    const request = input => plugin.request('harness.workbench', {token,workspaceId,...input}, {timeoutMs:120000})
    let reply = await request({command, args:args ?? {}})
    if (reply?.reconnect) {
      if (active === session) session = undefined
      continue
    }
    let text = ''
    while (reply?.more) {
      text += reply.chunk ?? ''
      reply = await request({more:reply.more})
      if (reply?.reconnect) throw Error('Harness restarted. Refresh to verify the result.')
    }
    return typeof reply?.chunk === 'string' ? JSON.parse(text+reply.chunk) : reply
  }
  throw Error('Reopen the Harness panel.')
}
