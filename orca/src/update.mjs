// Orca owns installation, provenance and permission review. An idle worker
// can stop long before Orca quits, so deactivate() cannot be used as Quit.
import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'
import { promisify } from 'node:util'

const run = promisify(execFile)
const stateKey = 'harness.pluginUpdate'
const unavailable = 'Use Orca Settings → Plugins to update this installation.'

// Bind the CLI to the profile and plugin the worker was loaded from. A
// source checkout or development worker must never update an installed copy.
export function installation(url) {
  const bundle = resolve(dirname(fileURLToPath(url)), '../..')
  const key = basename(dirname(bundle))
  const root = resolve(bundle, '../..')
  if (basename(root) !== 'plugins' || !/^(danceiny|local)\.harness$/i.test(key) ||
      !/^[a-f0-9]{64}$/.test(basename(bundle))) return null
  return {profile:dirname(root), key, hash:basename(bundle)}
}

export function localOrca(profile) {
  const name = process.platform === 'linux' ? 'orca-ide' : 'orca'
  const cli = [process.resourcesPath && join(process.resourcesPath, 'bin', 'orca'),
    '/Applications/Orca.app/Contents/Resources/bin/orca',
    ...[join(homedir(), '.local/bin'), '/opt/homebrew/bin', '/usr/local/bin', '/usr/bin']
      .map(dir => join(dir, name))].find(path => path && isAbsolute(path) && existsSync(path))
  const env = {...process.env, ORCA_USER_DATA_PATH:profile}
  for (const key of ['ORCA_ENVIRONMENT','ORCA_PAIRING_CODE','ORCA_CLI_COMMAND','ELECTRON_RUN_AS_NODE'])
    delete env[key]
  return async (...args) => {
    if (!cli) throw Error('Orca CLI unavailable')
    try {
      const {stdout} = await run(cli, [...args, '--environment', 'local', '--json'], {
        env, cwd:'/', timeout:90000, maxBuffer:8*1024*1024
      })
      const reply = JSON.parse(stdout)
      if (reply.ok && reply.result) return reply.result
    } catch (e) {
      if (e.code === 3) return {status:'approval'}
    }
    throw Error('Orca CLI unavailable')
  }
}

async function offeredVersion(source) {
  if (source.kind === 'local-path' && isAbsolute(source.reference)) {
    const manifest = JSON.parse(await readFile(join(source.reference, 'orca-plugin.json'), 'utf8'))
    if (manifest.id !== 'harness') throw Error('Unexpected source')
    return manifest.version
  }
  if (source.kind === 'catalog') {
    const response = await fetch('https://raw.githubusercontent.com/stablyai/orca-community-plugins/main/status.json',
      {signal:AbortSignal.timeout(12000), redirect:'error'})
    if (!response.ok) throw Error('Catalog unavailable')
    const entry = (await response.json()).repos['danceiny/harness']
    if (entry?.state !== 'listed' || !entry.plugins.includes('danceiny.harness')) throw Error('Unlisted')
    const prefix = 'refs/tags/danceiny/harness/'
    if (!entry.ref.startsWith(prefix)) throw Error('Unexpected release')
    return entry.ref.slice(prefix.length).replace(/^v/, '')
  }
  // Git installs may track a branch, tag or pinned commit. Only Orca
  // can resolve that choice, and it offers no dry-run for plugin update.
  return null
}

export function updates(storage, version, install = installation(import.meta.url),
                        call = install && localOrca(install.profile), offered = offeredVersion) {
  let active
  async function perform(action) {
    if (!install) return {message:unavailable, automatic:false}
    const previous = await storage.get(stateKey)
    const automatic = action === 'enable' || (action !== 'disable' && previous?.automatic !== false)
    const reply = message => ({message, automatic})
    const state = {automatic, version, runtime:previous?.runtime || null}
    const save = () => storage.set(stateKey, {...state})
    const report = async message => {
      if (action === 'auto') await storage.set(stateKey, {...state, notice:message})
      return reply(message)
    }
    if (action === 'disable' || action === 'enable') {
      await save()
      return reply(automatic ? 'Automatic updates enabled.' : 'Automatic updates off.')
    }
    if (action === 'auto' && !automatic) return reply('Automatic updates off.')
    try {
      // Orca wakes workspace subscribers before its local RPC socket is
      // necessarily listening. Retry only this read, never the update.
      let status
      for (const ms of action === 'auto' ? [0,500,1000,2000,4000,8000] : [0]) {
        if (ms) await delay(ms)
        status = await call('status').catch(() => null)
        if (status?.runtime?.reachable) break
      }
      if (!status) return reply(unavailable)
      const runtime = status.runtime?.runtimeId
      if (status.target?.kind !== 'local' || !status.runtime?.reachable || !runtime)
        return reply(unavailable)
      const changed = state.runtime && state.runtime !== runtime
      state.runtime = runtime
      if (action === 'auto') {
        // Claim the new launch before Orca can replace this worker. A
        // different version means another update has already satisfied it.
        if (changed || previous?.version !== version || !previous?.runtime) await save()
        if (!changed || previous.version !== version)
          return reply('Updates are checked after Orca restarts.')
      }
      const list = await call('plugin', 'list')
      const plugin = list.plugins.find(p => p.pluginKey === install.key)
      if (!plugin || plugin.isDev || plugin.version !== version ||
          plugin.source?.contentHash !== install.hash) return reply(unavailable)
      // Community releases can lag a direct installation. Compare only
      // stable versions for sources whose version is knowable before update.
      if (action === 'check' || ['local-path','catalog'].includes(plugin.source.kind)) {
        const next = await offered(plugin.source)
        if (next === null) return reply('Orca follows your installed source. Choose Update plugin to sync it.')
        if (!/^\d+\.\d+\.\d+$/.test(next)) throw Error('Invalid version')
        const order = next.localeCompare(version, 'en', {numeric:true})
        if (order < 0) return reply('The source is older. Keeping this version.')
        if (!order) return reply('Harness plugin is up to date.')
        if (action === 'check') return reply('Version ' + next + ' available.')
      }
      active.installing = true
      const result = await call('plugin', 'update', install.key)
      if (result.status === 'approval')
        return report('Review the requested access in Orca Settings → Plugins. Current version kept.')
      if (result.pluginKey !== install.key) throw Error('Unexpected result')
      if (result.status === 'up-to-date') return reply('Harness plugin is up to date.')
      if (result.status === 'updated') return reply('Updated to ' + result.version + '. Reopen Harness Tools.')
      throw Error('Unknown result')
    } catch {
      return report('Could not check or update Harness. Check the plugin source and retry.')
    }
  }
  return function request(action) {
    if (active) {
      if (active.action === action) return active.promise
      const current = active
      return current.promise.then(result =>
        action === 'update' && current.installing ? result : request(action))
    }
    const promise = perform(action).finally(() => { active = undefined })
    active = {action, promise}
    return promise
  }
}
