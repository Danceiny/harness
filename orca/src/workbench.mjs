// All operations use the installed Harness CLI. The CLI owns the account,
// enrollment, authorization, revision checks and task state.
import {isAbsolute} from 'node:path'
import {links} from './links.mjs'

const reads = new Set(['compact', 'snapshot', 'claim_list', 'claim_verify', 'wake_status', 'preview'])
const writes = new Set([
  'join', 'server', 'create', 'invite', 'leave', 'remove', 'publish', 'announce', 'retract',
  'sync', 'offer', 'accept', 'refuse', 'cancel', 'claim_publish', 'claim_take', 'claim_park',
  'claim_reopen', 'claim_result', 'enable_wake', 'pause_wake', 'capture', 'checkpoint',
  'migration_check', 'migration_commit', 'migration_recover', 'migration_status'
])
const selected = new Set(['checkpoint', 'compact', 'claim_publish', 'offer', 'pause_wake'])
const busy = new Set()
const failed = text => ({kind:'failed', text})
const invalid = () => failed('Task changed. Refresh and select it again.')
const string = value => typeof value === 'string' && value.length > 0 && !value.includes('\0')
const named = (id, prefix) => string(id) && id.startsWith(prefix) && !/[\/\\\p{Cc}]/u.test(id)
const items = list => Array.isArray(list) ? list : []
const registration = 'To enable local actions, run harness auth channel desktop in your own terminal on the Orca host, then refresh. This is a CLI channel.'

function problem(result) {
  const text = result.stderr?.trim() || 'Harness CLI failed.'
  if (/unrecognized subcommand|unexpected argument '--/.test(text)) return {kind:'old',text}
  return failed(text)
}

function json(result, schema) {
  if (result.code !== 0 && !(schema && result.stdout?.trim())) throw problem(result)
  let doc
  try { doc = JSON.parse(result.stdout) }
  catch { throw result.code ? problem(result) : failed('Invalid Harness CLI response.') }
  if (schema && doc?.schema !== schema) throw failed('Expected ' + schema + ' from Harness CLI.')
  return doc
}

function stepArgs(step, root) {
  const {action, id, revision, item, text = '', review = ''} = step
  if (!string(root) || !isAbsolute(root) || !string(revision) || typeof text !== 'string' ||
      typeof review !== 'string' || text.includes('\0') || review.includes('\0')) throw invalid()
  if (action !== 'check' && !text.trim()) throw failed('Say what was checked.')
  if (['waive','attest'].includes(action) && (!string(item) || /^-|\p{Cc}/u.test(item)))
    throw failed('Invalid acceptance item.')
  const argv = ['-C', root]
  switch (action) {
    case 'attest':
      argv.push('dod', 'attest', item, '--evidence=' + text.trim())
      if (review) argv.push('--review=' + review)
      break
    case 'waive': argv.push('dod', 'waive', item, '--why=' + text.trim()); break
    case 'check': argv.push('dod', 'check', '--json'); break
    case 'checkpoint': argv.push('checkpoint', '--message=' + text.trim()); break
    case 'done': argv.push('done', '--summary=' + text.trim()); break
    default: throw failed('Invalid acceptance step.')
  }
  return [...argv, '--task=' + id]
}

export function workbench(run) {
  let shown, generation = 0
  // A write invalidates shown. Keep only the last rendered roots for its receipt.
  let rendered = new Set()
  const continued = new Set()
  const updating = new Map()
  const tasks = () => [...items(shown?.open), ...items(shown?.closed)]
  function task(id, open = false) {
    if (!named(id, 'T-')) throw invalid()
    const row = (open ? items(shown?.open) : tasks()).find(row => row.id === id)
    if (!row) throw invalid()
    return row
  }
  function forget() {
    shown = undefined
    generation++
  }

  // Two panels can share one worker. Reject a second submission instead of
  // queueing it against a board that the first operation may invalidate.
  async function change(fn, keep = false) {
    if (!shown) throw failed('Refresh the board first.')
    const account = shown.engineer?.home || 'default'
    if (busy.has(account)) throw failed('Another action is still running.')
    busy.add(account)
    try { return await fn() }
    finally {
      busy.delete(account)
      if (!keep) forget()
    }
  }

  async function board() {
    const version = ++generation
    try {
      const result = await run(['board','--json'], {view:'overview',allowFailure:true})
      const value = json(result, 'harness.board/v1')
      if (generation !== version) throw failed('The board changed. Refresh to read it again.')
      shown = value
      rendered = new Set(tasks().map(t => t.root).filter(r => string(r) && isAbsolute(r)))
      continued.clear()
      return {board:value, problem:null}
    } catch (error) {
      if (generation === version) forget()
      return {board:null, problem:error?.kind ? error : failed('Cannot read the Harness board.')}
    }
  }

  async function handoff(id) {
    const result = await run(['handoff','--json','--task',id], {view:'detail',allowFailure:true,timeoutMs:180000})
    return json(result, 'harness.handoff/v1')
  }

  async function team(input) {
    const action = input?.action
    if (!reads.has(action) && !writes.has(action)) throw failed('Invalid team operation.')
    if (selected.has(action)) task(input.task, true)
    if (Buffer.byteLength(JSON.stringify(input)) > 65536) throw failed('Team request too large.')
    const send = async () => json(await run(['desktop-team'], {
      input, channel:'desktop', timeoutMs:65000, allowFailure:true
    }))
    if (reads.has(action)) return send()
    if (input.confirmed !== true) throw failed('Confirm this action in the workbench.')
    return change(send)
  }

  async function govern(input) {
    const {action, id, revision} = input ?? {}
    const write = action !== 'overview'
    const token = value => typeof value === 'string' && /^[a-zA-Z0-9_.:-]{1,160}$/.test(value)
    const argv = ['govern', action]
    let request, count = write ? 2 : 1
    switch (action) {
      case 'overview': case 'enable': case 'pause': case 'tick': case 'retention-preview': break
      case 'batch': {
        const r = input.request
        const scope = r?.project
        const project = typeof scope === 'string' && scope.trim() && scope.length <= 255 &&
          !['.','..'].includes(scope) && !/[\\/\x00-\x1f]/.test(scope)
        const p = r?.policy
        const uint = n => Number.isSafeInteger(n) && n >= 0
        const size = r && Object.keys(r).length
        const valid = r?.command === 'start' ? size === 3 && project && token(r.request_id)
          : r?.command === 'policy' ? size === 3 && project && (
              (p === null && scope !== '*') ||
              (p && Object.keys(p).length === 5 && typeof p.enabled === 'boolean' &&
               ['manual','idle','scheduled'].includes(p.mode) &&
               [p.interval_minutes,p.daily_tokens,p.validation_tokens].every(uint)))
          : r?.command === 'validate' ? size === 2 && token(r.id) && r.id.startsWith('G-')
          : ['pause','resume','cancel','stop','retry'].includes(r?.command) &&
              size === 3 && token(r.id) && uint(r.revision)
        if (!valid) throw failed('Invalid governance batch.')
        argv.push('--request', '-')
        request = r
        count++
        break
      }
      case 'undo': case 'history-promote': case 'history-undo':
        if (!token(id) || !id.startsWith(action === 'undo' ? 'G-' : 'H-') || !token(revision))
          throw failed('Invalid governance selection.')
        argv.push('--request', '-')
        request = {id,revision}
        count += 2
        break
      default: throw failed('Invalid governance operation.')
    }
    if (Object.keys(input).length !== count || (write && input.confirmed !== true))
      throw failed('Invalid governance request.')
    const send = async () => {
      const doc = json(await run([...argv, '--json'], {input:request,channel:write ? 'desktop' : undefined,allowFailure:true}))
      if (!doc || typeof doc !== 'object' || Array.isArray(doc) || (!write && doc.schema !== 1))
        throw failed('Unexpected governance response.')
      return doc
    }
    return write ? change(send) : send()
  }

  async function accept(step) {
    const {root} = task(step?.id, true)
    if (updating.has(step.id)) throw failed('Wait for the previous check to refresh.')
    const argv = stepArgs(step, root)
    const options = {cwd:root, channel:'desktop', shown:step.revision, allowFailure:true,
      timeoutMs:step.action === 'checkpoint' ? 60000 : 3600000}
    return change(async () => {
      const result = await run(argv, options)
      if (step.action === 'check') {
        // A nonzero verdict with remaining items still answers the question.
        let verdict
        try { verdict = JSON.parse(result.stdout) } catch { throw problem(result) }
        if (verdict?.task !== step.id) throw problem(result)
        return {ok:verdict.done === true, text:''}
      }
      const text = result.stdout.trim()
      if (result.code !== 0) {
        if (step.action === 'done' && text)
          return {ok:false, text:[text,result.stderr.trim()].filter(Boolean).join('\n')}
        throw problem(result)
      }
      if (step.action !== 'done') {
        // The CLI acknowledged the write. Let the caller show that now.
        // The next detail read waits for the guarded, read-only verdict refresh.
        const update = async () => {
          const next = (await handoff(step.id)).acceptance?.accept?.revision
          if (string(next)) await run(['-C',root,'dod','check','--no-run','--json','--task='+step.id],
            {...options,shown:next,timeoutMs:180000})
        }
        // A failed refresh cannot turn an accepted write into a retry. A
        // subsequent handoff always reads the authoritative CLI state.
        updating.set(step.id,update().catch(()=>{}).finally(()=>updating.delete(step.id)))
      }
      return {ok:true, text}
    })
  }

  return async function dispatch(command, args = {}) {
    const {id, root, digest, approve, target = '', revision, days, usage} = args
    switch (command) {
      case 'surface': {
        const {action,result} = args
        if (!['section','select','checks','notes','decide','setup_approvals','accept','continue_task','orca_send','govern','team'].includes(action) ||
            !['success','failure'].includes(result) || (root !== '' && !rendered.has(root))) throw invalid()
        await run(['telemetry','surface','--action','orca_'+action,'--result',result],
          {cwd:root || '/',timeoutMs:3000})
        return null
      }
      case 'board': return board()
      case 'check_merge': case 'orca_chats': case 'orca_read': case 'orca_send':
        return links(command,args,shown)
      case 'handoff': {
        task(id)
        if (updating.has(id)) await updating.get(id)
        return handoff(task(id).id)
      }
      case 'evidence': {
        if (!string(id) || !/^E-[a-zA-Z0-9]+(?:-[a-zA-Z0-9]+)*$/.test(id))
          throw failed('Invalid evidence ID.')
        if (!string(root) || !isAbsolute(root) || !tasks().some(row => row.root === root))
          throw failed('Not the folder of a displayed task.')
        const result = await run(['evidence','show',id,'--json'], {cwd:root,allowFailure:true})
        return json(result, 'harness.evidence/v1')
      }
      case 'impact': {
        if (![7,30].includes(days) || typeof usage !== 'boolean') throw failed('Invalid reporting period.')
        const result = await run(['board','--json'], {view:(usage ? 'usage' : 'impact') + days,
          timeoutMs:usage ? 180000 : 60000})
        const doc = json(result, 'harness.impact/v1')
        if (doc.days !== days) throw failed('Unexpected reporting period.')
        return doc
      }
      case 'team': return team(args.input)
      case 'govern': return govern(args.input)
      case 'setup_approvals':
        return change(async () => {
          if (process.platform !== 'darwin') throw failed(registration)
          const result = await run(['desktop-team'], {input:{action:'enable'}, channel:'desktop',
            timeoutMs:65000, allowFailure:true})
          if (json(result)?.enabled !== true) throw failed(registration)
          // The first confirmed action may follow immediately after enrollment.
          return null
        }, true)
      case 'accept': return accept(args.step)
      case 'continue_task': {
        const row = task(id, true)
        if (!string(revision) || row.next_action !== 'check' || row.block_revision !== revision || continued.has(id)) throw invalid()
        return change(async () => {
          // The UI intentionally sends one request per selected task and refreshes after the batch.
          continued.add(id)
          const result = await run(['delegate','--quiet','--task',id], {revision,timeoutMs:720000})
          const report = json(result)
          if (typeof report?.status !== 'string') throw failed('No agent report returned.')
          return report
        }, true)
      }
      case 'choose_decision': {
        const {choice} = args
        const row = items(shown?.business_decisions).find(d => d.id === id)
        if (!string(id) || !/^B-[a-f0-9]{32}$/.test(id) ||
            !string(revision) || !/^[a-f0-9]{32}$/.test(revision) ||
            row?.status !== 'pending' || row.revision !== revision ||
            !string(choice) || !items(row.options).includes(choice))
          throw failed('Decision changed. Refresh and review the current options.')
        if (!items(shown.channels).includes('desktop')) throw failed(registration)
        if (shown.can_choose_business !== true) throw failed('Check the desktop channel identity.')
        // Business choices never route through auth approve. A lost reply
        // invalidates this snapshot too; read the receipt before another action.
        return change(async () => {
          const updated = json(await run(['decision','choose','--id',id,'--revision',revision,
            '--option=' + choice], {channel:'desktop'}))
          if (updated?.id !== id || updated.revision !== revision || updated.choice !== choice ||
              !string(updated.receipt) || !['accepted','claimed','succeeded','failed'].includes(updated.status))
            throw failed('Cannot confirm this decision. Refresh to check its receipt.')
          return updated
        })
      }
      case 'decide': {
        const request = items(shown?.requests).find(r => r.id === id && r.digest === digest)
        if (!named(id,'R-') || !string(digest) || !request || typeof approve !== 'boolean' ||
            typeof target !== 'string' || target.includes('\0'))
          throw failed('Request changed. Refresh and select it again.')
        if (approve && request.level === 'red' && request.target &&
            request.target.toLowerCase() !== target.trim().toLowerCase())
          throw failed('Enter the target shown on this request.')
        const argv = approve ? ['auth','approve','--once'] : ['auth','deny']
        argv.push('--shown='+digest, '--', id)
        if (approve && target) argv.push(target)
        return change(async () => {
          await run(argv, {channel:'desktop'})
          return null
        })
      }
      default: throw failed('Unknown workbench operation.')
    }
  }
}
