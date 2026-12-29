// A private pipe to the installed Desktop. No shell, workspace binary,
// listening port, credentials in arguments, or terminal transcript.
import { spawn } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { homedir, platform } from 'node:os'
import { join } from 'node:path'

export const error = (text, kind = 'failed') => ({ok:false, error:{kind, text}})
const interrupted = () => error('Desktop disconnected. Refresh to check the result before trying again.')

export function installed(home = homedir(), os = platform()) {
  if (os === 'darwin') {
    let old = false
    for (const dir of [join(home,'Applications'), '/Applications']) {
      const contents = join(dir,'Harness.app/Contents')
      const file = join(contents,'MacOS/harness-desktop')
      if (!existsSync(file)) continue
      try {
        // Earlier versions ignore the option and would open a second window.
        if (readFileSync(join(contents,'Info.plist'),'utf8').includes('harness.orca/v1')) return {file}
      } catch { /* incomplete installation */ }
      old = true
    }
    if (old) return error('Update Harness Desktop to use this panel.', 'old')
  } else if (os === 'linux') {
    const file = join(home,'.local/bin/harness-desktop')
    if (existsSync(file)) return {file}
  }
  return error('Install Harness Desktop on the Orca host.', 'missing')
}

// Each open panel sees only its own displayed board and pending decisions.
export function companion(locate = installed) {
  let current
  function start() {
    const found = locate()
    if (!found.file) return found
    const env = {...process.env}
    // Never select a CLI, human channel or task based on the parent workspace.
    for (const key of ['HARNESS_BIN','HARNESS_PROJECT','HARNESS_SESSION','HARNESS_HUMAN_CHANNEL',
      'HARNESS_DESKTOP_ACCEPT','HARNESS_DESKTOP_CONTINUE']) delete env[key]
    const child = spawn(found.file, ['--orca-panel'], {cwd:'/', env, stdio:['pipe','pipe','ignore']})
    let next = 0, stopped = false, buffer = '', connected = false
    const pending = new Map()
    const opening = setTimeout(() => stop(error('Desktop did not respond.', 'old')), 30000)
    function stop(problem = interrupted()) {
      if (stopped) return
      stopped = true
      clearTimeout(opening)
      if (current === channel) current = undefined
      for (const {finish} of pending.values()) finish(problem)
      pending.clear()
      // The backend drains accepted work on EOF. An obsolete desktop
      // which never sent the handshake can't have accepted any work.
      child.stdin?.end()
      if (!connected && child.exitCode === null && !child.killed) child.kill()
    }
    const channel = {stop, call(command, args) {
      if (pending.size >= 24) return error('Too many requests. Wait for Desktop to finish.')
      const id = ++next
      const line = JSON.stringify({id, command, args}) + '\n'
      if (Buffer.byteLength(line) > 256 * 1024) return error('Desktop request too large.')
      return new Promise(resolve => {
        const timer = setTimeout(() => {
          pending.delete(id)
          resolve(error('Desktop timed out. Check the task before retrying.'))
        }, 3700000)
        const finish = result => { clearTimeout(timer); resolve(result) }
        pending.set(id, {line, finish})
        if (connected) child.stdin.write(line)
      })
    }}
    child.once('error', () => stop(error('Cannot start Harness Desktop. Check installation.', 'missing')))
    child.once('close', () => stop())
    child.stdin.on('error', () => stop())
    child.stdout.on('error', () => stop())
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', data => {
      buffer += data
      if (buffer.length > 32 * 1024 * 1024) return stop(error('Desktop response too large.'))
      for (let end; !stopped && (end = buffer.indexOf('\n')) >= 0;) {
        let reply
        try { reply = JSON.parse(buffer.slice(0,end)) }
        catch { return stop(error('Invalid Desktop response.')) }
        buffer = buffer.slice(end+1)
        if (!connected) {
          if (reply?.protocol !== 'harness.orca/v1') return stop(error('Update Harness Desktop.', 'old'))
          clearTimeout(opening)
          connected = true
          for (const {line} of pending.values()) child.stdin.write(line)
          continue
        }
        const receipt = pending.get(reply?.id)
        if (!receipt) continue
        pending.delete(reply.id)
        receipt.finish(reply.ok === true ? {ok:true,value:reply.value} :
          reply.ok === false && reply.error ? {ok:false,error:reply.error} : error('Invalid Desktop response.'))
      }
    })
    return channel
  }
  return {
    call(command, args) {
      if (!current) {
        const opened = start()
        if (!opened.call) return opened
        current = opened
      }
      return current.call(command, args)
    },
    close() { current?.stop() }
  }
}
