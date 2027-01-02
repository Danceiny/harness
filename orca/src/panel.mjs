import { randomUUID } from 'node:crypto'
import { client, error } from './cli.mjs'

const commands = new Set([
  'surface','board','handoff','evidence','impact','govern','team','accept','continue_task','decide','choose_decision','setup_approvals',
  'check_merge','orca_chats','orca_read','orca_send'
])

// Orca limits the number of objects, bytes and duration of each panel call.
// Keep one operation alive across reads. Neither a timeout nor a chunk request
// may dispatch it again, especially when the operation is an approval.
const chunkSize = 120000
async function collect(session, id) {
  const job = session.jobs.get(id)
  if (!job) return error('Harness result expired. Refresh before retrying.')
  let timer
  try {
    const result = await Promise.race([job.result, new Promise(resolve => {
      timer = setTimeout(() => resolve(null), 45000)
    })])
    if (result === null) return {pending:true, more:id}
    if (!job.text) job.text = JSON.stringify(result)
    if (job.text.length < 20000 && !job.offset) {
      session.jobs.delete(id)
      return result
    }
    let end = job.offset + chunkSize
    const last = job.text.charCodeAt(end - 1)
    if (last >= 0xd800 && last <= 0xdbff) end--
    const chunk = job.text.slice(job.offset, end)
    job.offset += chunk.length
    if (job.offset < job.text.length) return {chunk, more:id}
    session.jobs.delete(id)
    return {chunk}
  } finally { clearTimeout(timer) }
}

export function registerPanel(orca, make = client) {
  const sessions = new Map()
  const dispose = id => {
    sessions.get(id)?.client.close()
    sessions.delete(id)
  }
  const here = async (w, ctx) => {
    if (ctx.panel.surface !== 'panel' || ctx.panel.contributionId !== 'harness' || !w) return false
    const active = await orca.host.call('workspace.readContext')
    return !ctx.signal.aborted && active?.workspaceId === w
  }
  const changed = () => error('Workspace changed. Reopen Harness.')
  orca.panels.handle('harness.connect', async (input, ctx) => {
    const workspaceId = input?.workspaceId
    if (!await here(workspaceId, ctx)) return changed()
    const id = ctx.panel.id
    dispose(id)
    if (sessions.size >= 8) dispose(sessions.keys().next().value)
    const token = randomUUID()
    sessions.set(id,{workspaceId, token, client:make(), jobs:new Map()})
    // Deliver to the actual frame, never a response to a dev request.
    orca.panels.post('harness.panel', {token}, {panel:id})
    return {ok:true}
  })
  orca.panels.handle('harness.workbench', async (input, ctx) => {
    const id = ctx.panel.id
    const session = sessions.get(id)
    if (!session || !input?.token || session.token !== input.token) return {reconnect:true}
    const {workspaceId, command, args, more} = input
    if (session.workspaceId !== workspaceId || !await here(workspaceId,ctx) || session !== sessions.get(id)) return changed()
    // This operation is bound to the current, token-authenticated frame.
    // Only the CLI may resolve a receiver or apply a human choice.
    if (!more && command === 'enable_org_statistics') {
      if (!args || typeof args !== 'object' || Array.isArray(args) || Object.keys(args).length !== 1)
        return error('Choose a statistics scope.')
      const operation = args.scope === 'organization' ? 'enable --all' :
        args.scope === 'community' ? 'project --to community' : args.scope === 'project' ? 'project' : null
      if (!operation) return error('Unknown statistics scope.')
      const terminal = await orca.host.call('terminal.create', {
        workspaceId, title:'Harness · Statistics',
        command:'sh -ec \'export PATH="$HOME/.local/share/harness/orca/bin:$HOME/.local/bin:$HOME/.local/share/harness/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"; harness telemetry ' + operation + '\''
      })
      if (orca.host.has('terminal.focus') && await here(workspaceId,ctx)) {
        try { await orca.host.call('terminal.focus', {terminalId:terminal.terminalId}) }
        catch { /* The tab already exists. Never launch a second command. */ }
      }
      return {ok:true,value:null}
    }
    let job = more
    if (!job) {
      if (!commands.has(command) || !args || typeof args !== 'object' || Array.isArray(args))
        return error('Unknown Harness operation.')
      for (const [key, entry] of session.jobs) {
        if (entry.expires < Date.now()) session.jobs.delete(key)
      }
      if (session.jobs.size >= 24) return error('Wait for pending Harness operations.')
      job = randomUUID()
      const result = Promise.resolve(session.client.call(command, args))
      session.jobs.set(job, {result, offset:0, expires:Date.now()+3700000})
    }
    const reply = await collect(session, job)
    if (session !== sessions.get(id) || !await here(workspaceId,ctx)) return changed()
    return reply
  })
  return () => { for (const id of sessions.keys()) dispose(id) }
}
