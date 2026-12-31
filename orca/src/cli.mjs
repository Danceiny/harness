// The worker only launches fixed CLI operations. Never execute a command from
// the active checkout, a terminal environment, or an argument supplied by HTML.
import {spawn} from 'node:child_process'
import {accessSync, constants, statSync} from 'node:fs'
import {homedir} from 'node:os'
import {isAbsolute, join} from 'node:path'
import {workbench} from './workbench.mjs'

export const error = (text,kind='failed') => ({ok:false, error:{kind,text}})

export function installed(home=homedir(), system=['/opt/homebrew/bin','/usr/local/bin','/usr/bin']) {
  const dirs = [join(home,'.local/share/harness/orca/bin'),join(home,'.local/bin'),
    join(home,'.local/share/harness/bin'),...system]
  for (const dir of dirs) {
    if (!isAbsolute(dir)) continue
    const file = join(dir,'harness')
    try {
      accessSync(file,constants.X_OK)
      if (statSync(file).isFile()) return {file}
    } catch { /* try the next installation */ }
  }
  return error('Install the workbench CLI from Harness Tools.', 'missing')
}

function invoke(file,argv,{cwd='/',input,channel,view,shown,revision,allowFailure,timeoutMs=60000}) {
  const env = {...process.env, HARNESS_UPDATE:'off', HARNESS_NO_UPDATE:'1', HARNESS_TELEMETRY_ORCA:'1'}
  for (const name of ['HARNESS_BIN','HARNESS_SESSION','HARNESS_PROJECT',
      'HARNESS_HUMAN_CHANNEL','HARNESS_DESKTOP_VIEW','HARNESS_DESKTOP_ACCEPT','HARNESS_DESKTOP_CONTINUE'])
    delete env[name]
  // Preserve agent-origin markers. Only the CLI can authorize a human action.
  if (channel) env.HARNESS_HUMAN_CHANNEL = channel
  if (view) env.HARNESS_DESKTOP_VIEW = view
  if (shown) env.HARNESS_DESKTOP_ACCEPT = shown
  if (revision) env.HARNESS_DESKTOP_CONTINUE = revision
  if (argv[0]==='agent') {
    delete env.ORCA_CLI_COMMAND
    delete env.ORCA_PAIRING_CODE
    delete env.ORCA_ENVIRONMENT
  }
  env.PATH = [...new Set([join(homedir(),'.local/bin'),'/opt/homebrew/bin','/usr/local/bin',
    ...String(env.PATH||'').split(':').filter(isAbsolute),'/usr/bin','/bin'])].join(':')
  return new Promise((resolve,reject)=>{
    const child = spawn(file,argv,{cwd,env,stdio:['pipe','pipe','pipe']})
    let stdout='', stderr='', size=0, stopped=false
    const timer=setTimeout(()=>abort('Harness timed out. Check the task before retrying.'),timeoutMs)
    function abort(text) {
      if (stopped) return
      stopped=true
      clearTimeout(timer)
      if (child.exitCode===null && !child.killed) child.kill()
      reject({kind:'failed',text})
    }
    function read(stream, append) {
      stream.setEncoding('utf8')
      stream.on('data',data=>{
        if (stopped) return
        size+=Buffer.byteLength(data)
        if (size>32*1024*1024) return abort('Harness response too large.')
        append(data)
      })
      stream.on('error',()=>abort('Harness response was interrupted.'))
    }
    child.once('error',()=>abort('Cannot run Harness CLI. Check installation and task folder.'))
    child.once('close',code=>{
      clearTimeout(timer)
      if (stopped) return
      if (code===null || (code!==0 && !allowFailure))
        return reject({kind:'failed',text:stderr.trim().slice(0,4096)||'Harness exited. Refresh before retrying.'})
      resolve({stdout,stderr,code})
    })
    read(child.stdout,data=>{stdout+=data})
    read(child.stderr,data=>{stderr+=data})
    child.stdin.on('error',()=>abort('Harness input was interrupted. Refresh before retrying.'))
    child.stdin.end(input===undefined ? undefined : JSON.stringify(input))
  })
}

export function client(locate=installed) {
  let closed=false, checked, file
  const dispatch=workbench(async (argv,options={})=>{
    if (closed) throw error('Workspace changed.').error
    const found=locate()
    if (!found.file) throw found.error
    if (file!==found.file) {file=found.file; checked=undefined}
    if (!checked) {
      checked=invoke(file,['desktop-team','--help'],{allowFailure:true}).then(result=>{
        if (result.code!==0) throw error('Install the workbench CLI from Harness Tools.', 'old').error
      }).catch(reason=>{checked=undefined;throw reason})
    }
    await checked
    if (closed) throw error('Workspace changed.').error
    return invoke(found.file,argv,options)
  })
  return {
    async call(command,args) {
      try {
        if (closed) return error('Workspace changed.')
        if (Buffer.byteLength(JSON.stringify(args??{}))>256*1024) return error('Request too large.')
        return {ok:true,value:await dispatch(command,args)}
      } catch (e) {
        if (command.startsWith('orca_')) return {ok:false,error:e?.text||'unavailable'}
        return e?.kind ? {ok:false,error:e} : error('Harness operation failed. Refresh before retrying.')
      }
    },
    close() { closed=true }
  }
}
