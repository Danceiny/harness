// Local read-only checks and explicit chat delivery. No executable, shell command,
// repository, working directory or chat address is accepted from panel input.
import {execFile} from 'node:child_process'
import {accessSync, constants, realpathSync, statSync} from 'node:fs'
import {isAbsolute, join} from 'node:path'

const paths = {
  git:['/usr/bin/git'],
  gh:['/opt/homebrew/bin/gh','/usr/local/bin/gh','/usr/bin/gh'],
  orca:['/Applications/Orca.app/Contents/Resources/bin/orca','/opt/homebrew/bin/orca',
    '/usr/local/bin/orca','/usr/bin/orca-ide','/usr/bin/orca'],
}
const problem = text => ({kind:'failed',text})

function binary(tool) {
  for (const path of paths[tool]) {
    try {
      const file = realpathSync(path)
      if (!/^\/(?:usr\/|opt\/|Applications\/Orca\.app\/)/.test(file)) continue
      if (!statSync(file).isFile()) continue
      accessSync(file,constants.X_OK)
      return file
    } catch {}
  }
  throw problem('missing')
}

function run(tool,args) {
  const file = binary(tool)
  const env = {...process.env,PATH:'/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin',
    GH_PROMPT_DISABLED:'1',GH_NO_UPDATE_NOTIFIER:'1',GH_PAGER:'cat'}
  for (const key of Object.keys(env)) {
    if (/^(?:GIT_|ORCA_|HARNESS_|NODE_OPTIONS$|NODE_PATH$|DYLD_|LD_PRELOAD$)/.test(key)) delete env[key]
  }
  return new Promise((resolve,reject) => {
    const child = execFile(file,args,{
      cwd:'/', env, shell:false, timeout:tool==='orca'?60000:12000,
      maxBuffer:tool==='orca'?8*1024*1024:64*1024, killSignal:'SIGKILL',
    },(error,stdout) => error ? reject(problem('unavailable')) : resolve(stdout))
    child.stdin?.end()
  })
}

const isString = value => typeof value === 'string'
const stringOrNull = value => isString(value) ? value : null
const rootPath = root => isString(root) && isAbsolute(root) && !root.includes('\0')
const sessionId = value => stringOrNull(value)?.replace(/^orca_session_id:/,'')
const rows = (board,section) => Array.isArray(board?.[section]) ? board[section] : []

async function agent(execute,...args) {
  try {
    const raw = await execute('orca',['agent',...args,'--environment','local','--json'])
    const {ok,result} = JSON.parse(raw)
    if (ok === true && result && typeof result === 'object' && !Array.isArray(result)) return result
  } catch (e) {
    if (e?.text === 'missing') throw e
  }
  throw problem('unavailable')
}

async function chats(execute,root) {
  const result = await agent(execute,'list')
  if (!Array.isArray(result.agents)) throw problem('unavailable')
  const chats = []
  for (const row of result.agents) {
    if (row?.kind !== 'chat') continue
    const id = sessionId(row.orcaSessionId), tree = row.worktreeId
    if (!id || !/^[A-Za-z0-9-]+$/.test(id) || !isString(tree)) continue
    const pos = tree.indexOf('::')
    const matched = pos >= 0 && tree.slice(pos+2) === root
    chats.push({id,tree,matched,title:stringOrNull(row.title),workspace:stringOrNull(row.workspace),
      repo:stringOrNull(row.repo),agent:stringOrNull(row.agent),state:stringOrNull(row.state)})
  }
  chats.sort((a,b) => Number(b.matched)-Number(a.matched))
  return {chats,truncated:result.truncated === true}
}

function history(reply,session) {
  if (reply.kind !== 'chat' || sessionId(reply.orcaSessionId) !== session) throw problem('changed')
  if (!Array.isArray(reply.entries)) throw problem('unavailable')
  const entries = []
  let tools = 0, running = 0
  for (let i = reply.entries.length-1; i >= 0 && entries.length < 8; i--) {
    const item = reply.entries[i]
    if (item?.kind === 'tool' && !entries.length) {
      tools++
      if (item.state === 'running') running++
    } else if (item?.kind === 'message' && ['assistant','user'].includes(item.role) &&
        isString(item.text) && item.text.trim()) {
      entries.unshift({role:item.role,text:item.text})
    }
  }
  return {entries,tools,running,state:stringOrNull(reply.state)}
}

async function chat(execute,command,args,board) {
  const {id,session,tree,direct,text} = args
  const sending = command === 'orca_send'
  const shortcut = sending && direct === true
  const row = rows(board,'open').find(t=>t?.id===id) ||
    (!shortcut && rows(board,'closed').find(t=>t?.id===id))
  if (!isString(id) || !id || !rootPath(row?.root)) throw problem('stale')
  if (sending && (!isString(text) || !text.trim() || text.startsWith('-') || text.includes('\0') ||
      Buffer.byteLength(text)>16000 || (direct != null && typeof direct !== 'boolean'))) throw problem('invalid')
  const result = await chats(execute,row.root)
  if (command === 'orca_chats') return result
  // Re-resolve on every read/send. Manual selection can target a different
  // workspace. A shortcut requires the unique current match and a full list.
  const selected = result.chats.filter(c=>c.id===session)
  if (selected.length !== 1 || selected[0].tree !== tree) throw problem('changed')
  if (shortcut && (result.truncated || !selected[0].matched ||
      result.chats.filter(c=>c.matched).length !== 1)) throw problem('changed')
  const address = 'orca_session_id:'+session
  if (!sending) return history(await agent(execute,'read',address,'--limit','100'),session)
  try {
    const receipt = await agent(execute,'send',address,text)
    if (receipt.accepted === false || (receipt.accepted !== true && !receipt.requestId) ||
        (receipt.orcaSessionId != null && sessionId(receipt.orcaSessionId)!==session)) throw problem('uncertain')
    return null
  } catch {
    // A lost acknowledgement may follow a successful write. Never retry it.
    throw problem('uncertain')
  }
}

function pullNumber(row) {
  const block = row.blocked ?? row.previous_block
  for (const field of [block?.need,block?.reason,row.title]) {
    if (!isString(field)) continue
    const refs = new Set(Array.from(field.matchAll(/\bPR\s*#\s*([1-9]\d{0,8})\b/gi), m=>Number(m[1])))
    if (refs.size) return refs.size===1 ? [...refs][0] : null
  }
  return null
}

async function origin(execute,root) {
  if (!rootPath(root) || !statSync(join(root,'.git'),{throwIfNoEntry:false})) return null
  const url = (await execute('git',['-C',root,'config','--local','--no-includes','--get','remote.origin.url'])).trim()
  const match = /^(?:https:\/\/github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)(.+)$/.exec(url)
  const repo = match?.[1].replace(/\.git$/,'')
  return repo && /^[a-zA-Z0-9_][a-zA-Z0-9_.-]*\/[a-zA-Z0-9_][a-zA-Z0-9_.-]*$/.test(repo) ? repo : null
}

async function merge(execute,{id,revision,number},board) {
  if (!isString(id) || !id || !isString(revision) || !revision || !Number.isInteger(number)) return null
  const row = rows(board,'open').find(t=>t?.id===id && t.block_revision===revision)
  const project = row?.project_name
  if (!rootPath(row?.root) || !isString(project) || !project || pullNumber(row)!==number) return null
  try {
    let repo
    if (statSync(row.root,{throwIfNoEntry:false})?.isDirectory()) {
      repo = await origin(execute,row.root)
    } else {
      // A retired worktree may use a surviving sibling only if all known
      // origins for this project agree. Never guess a repository from a title.
      const roots = new Set([...rows(board,'open'),...rows(board,'closed')]
        .filter(r=>r?.project_name===project).map(r=>r.root))
      const end = Date.now()+12000
      for (const root of roots) {
        if (Date.now()>end) return null
        const name = await origin(execute,root)
        if (name && repo && name!==repo) return null
        if (name) repo = name
      }
    }
    if (!repo || repo.split('/')[1].toLowerCase() !== project.toLowerCase()) return null
    const data = JSON.parse(await execute('gh',['pr','view',String(number),'--repo','github.com/'+repo,
      '--json','state,number']))
    if (data?.number !== number || !['OPEN','CLOSED','MERGED'].includes(data.state)) return null
    return {repo,number,state:data.state}
  } catch { return null }
}

// Read only the exact target verified by the CLI for the displayed request.
// An active task need not be blocked or mention a PR in its title.
async function requestMerge(execute,{requestId,digest},board) {
  if (!isString(requestId) || !isString(digest) || !digest) return null
  const row=rows(board,'requests').find(r=>r.id===requestId && r.digest===digest)
  const {repo,number,head}=row?.merge_target || {}
  if (!/^[a-zA-Z0-9_][a-zA-Z0-9_.-]*\/[a-zA-Z0-9_][a-zA-Z0-9_.-]*$/.test(repo) ||
      !Number.isSafeInteger(number) || number<1) return null
  try {
    const data = JSON.parse(await execute('gh',['pr','view',String(number),'--repo','github.com/'+repo,
      '--json','state,number,headRefOid,url,mergedAt,mergeCommit']))
    if (data?.number !== number || !['OPEN','CLOSED','MERGED'].includes(data.state)) return null
    if (data.url?.toLowerCase() !== ('https://github.com/'+repo+'/pull/'+number).toLowerCase() ||
        !/^[a-f0-9]{40}$/i.test(data.headRefOid)) return null
    if (data.state==='MERGED' && (!Number.isFinite(Date.parse(data.mergedAt)) ||
        !/^[a-f0-9]{40}$/i.test(data.mergeCommit?.oid))) return null
    if (data.state==='OPEN' && (data.mergedAt || data.mergeCommit)) return null
    if (head && head!==data.headRefOid) return null
    return {repo,number,state:data.state,head:data.headRefOid}
  } catch { return null }
}

export async function links(command,args,board,execute=run) {
  if (command === 'check_merge' && args?.requestId) return requestMerge(execute,args,board)
  if (command === 'check_merge') return merge(execute,args??{},board)
  if (!['orca_chats','orca_read','orca_send'].includes(command)) throw problem('invalid')
  return chat(execute,command,args??{},board)
}
