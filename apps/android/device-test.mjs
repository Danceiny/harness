// The real app on a running emulator, against the real other end (`a_desk_for_the_device_test` in
// apps/desktop/src/phone.rs). Usage: node device-test.mjs <what that prints> <folder for the pictures>
// The emulator must have the app installed, and is given the PIN 1234.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'

const [heard, pictures] = process.argv.slice(2)
const APP = 'local.harness.phone'
// Nothing may wait for ever: a call that does not come back says which one it was.
const adb = (...args) => execFileSync('adb', args, { encoding: 'utf8', maxBuffer: 1 << 26, timeout: 30_000 })
const shell = command => adb('shell', command)
const sleep = ms => new Promise(done => setTimeout(done, ms))
const decided = () => [...readFileSync(heard, 'utf8').matchAll(/^DECIDED (.*)$/gm)].map(([, one]) => JSON.parse(one))
mkdirSync(pictures, { recursive: true })
let shots = 0
let on
const picture = name => writeFileSync(`${pictures}/${++shots}-${name}.png`, execFileSync('adb', ['exec-out', 'screencap', '-p'], { maxBuffer: 1 << 26, timeout: 30_000 }))

async function until(what, check, seconds = 40) {
  console.log(new Date().toISOString().slice(11, 19), what)
  for (let left = seconds * 2; left > 0; left--) {
    const found = await check()
    if (found) return found
    await sleep(500)
  }
  picture('stuck')
  if (on) console.log('the page says:', await on(said).catch(String), '|', await on('document.body.innerText').catch(String))
  const lines = (text, pattern) => text.split('\n').filter(line => pattern.test(line)).slice(-60).join('\n')
  shell('uiautomator dump /sdcard/seen.xml || true')
  console.log('on the screen:', [...shell('cat /sdcard/seen.xml || true').matchAll(/(?:text|content-desc)="([^"]+)"/g)].map(([, text]) => text).join(' | '))
  console.log(lines(shell('dumpsys window'), /mCurrentFocus|mFocusedApp|Window #|mAwake|isKeyguardShowing/))
  console.log(lines(shell('logcat -d'), new RegExp(`${APP}|AndroidRuntime|biometric|authsession|credential`, 'i')))
  throw new Error(`never: ${what}`)
}

/** The page inside the web view, through its debugging port. */
async function page() {
  const pid = await until('the app runs', () => { try { return shell(`pidof ${APP}`).trim() } catch { return '' } })
  await until('the web view', () => shell('cat /proc/net/unix').includes(`webview_devtools_remote_${pid}`))
  adb('forward', 'tcp:9222', `localabstract:webview_devtools_remote_${pid}`)
  const [target] = await until('the page', async () => {
    const list = await (await fetch('http://127.0.0.1:9222/json')).json()
    return list.length > 0 && list
  })
  const socket = new WebSocket(target.webSocketDebuggerUrl)
  await new Promise((done, fail) => { socket.onopen = done; socket.onerror = fail; setTimeout(fail, 10_000, new Error('the page does not take a connection')) })
  const waiting = new Map()
  let last = 0
  socket.onmessage = ({ data }) => {
    const { id, result, error } = JSON.parse(data)
    waiting.get(id)?.(result ?? { exceptionDetails: error })
  }
  return expression => new Promise((done, fail) => {
    setTimeout(fail, 10_000, new Error(`the page does not answer: ${expression}`))
    waiting.set(++last, ({ result, exceptionDetails }) => (exceptionDetails ? fail(new Error(JSON.stringify(exceptionDetails))) : done(result.value)))
    socket.send(JSON.stringify({ id: last, method: 'Runtime.evaluate', params: { expression, returnByValue: true, awaitPromise: true, userGesture: true } }))
  })
}

const press = key => `document.querySelector('[data-key="${key}"]').click()`
const type = (key, text) => `{ const field = document.querySelector('[data-key="${key}"]'); field.value = '${text}'; field.dispatchEvent(new Event('input')) }`
const has = selector => `!!document.querySelector('${selector}')`
const said = `document.getElementById('said').textContent`

shell('svc power stayon true')
// The app must not be behind the lock screen. A device that has just started says for a while that it shows none, and
// then does: so lock it, see that it is locked, and unlock it as a person would.
const behind = () => /isKeyguardShowing=true/.test(shell('dumpsys window'))
shell('locksettings set-pin 1234')
shell('input keyevent KEYCODE_SLEEP')
await until('the device is locked', behind)
await until('the device is unlocked', async () => {
  shell('input keyevent KEYCODE_WAKEUP')
  shell('wm dismiss-keyguard')
  await sleep(2000)
  shell('input text 1234')
  shell('input keyevent KEYCODE_ENTER')
  await sleep(2000)
  return !behind()
}, 5)
shell(`pm grant ${APP} android.permission.POST_NOTIFICATIONS`)
shell(`am start -W -n ${APP}/.MainActivity`)
on = await page()

await until('the form to pair', () => on(has('[data-key=scan]')))
picture('unpaired')
await on(`document.querySelector('summary').click()`)
await on(type('pair-address', '10.0.2.2'))
await on(type('pair-code', 'BADB-ADBA-DBAD-BADB') + press('pair'))
await until('a wrong code is said', () => on(said))
assert.ok(await on(has('[data-key=scan]')), 'a wrong code lets nobody in')
picture('wrong-code')
await on(type('pair-code', 'good-good-good-good') + press('pair'))
await until('the board', () => on(has('.row')))
picture('board')
assert.equal(behind(), false, 'the app is on the screen')

const look = () => shell(`cmd jobscheduler run -f ${APP} 1`)
const notified = () => new RegExp(`NotificationRecord.*${APP}`).test(shell('dumpsys notification --noredact'))
look()
await sleep(5000)
assert.equal(notified(), false, 'what is on the screen is no news')

// A red line: nothing before its target is typed, and nothing leaves before the screen lock is passed.
const approve = '[data-key^=approve]'
assert.equal(await on(`document.querySelector('${approve}').disabled`), true)
const target = await on(`document.querySelector('input').placeholder.match(/Type (.*) to approve/)[1]`)
const request = await on(`document.querySelector('${approve}').dataset.key.slice(8)`)
await on(type(`target-${request}`, target) + press(`approve-${request}`))
const locked = () => /BiometricPrompt|Credential|AuthContainer/.test(shell('dumpsys window windows'))
await until('the screen lock is asked for', locked)
await sleep(2000)
// No picture: Android keeps this window out of every one.
assert.deepEqual(decided(), [], 'nothing is sent before that')
// The first Back may only close the keyboard of the PIN.
await until('Back closes the screen lock', async () => {
  shell('input keyevent KEYCODE_BACK')
  await sleep(1500)
  return !locked()
}, 3)
await until('backing out is no approval', async () => (await on(said)).includes('Not approved'))
assert.deepEqual(decided(), [])
await sleep(1000)
await on(press(`approve-${request}`))
await until('the screen lock again', locked)
await sleep(2000)
shell('input text 1234')
shell('input keyevent KEYCODE_ENTER')
await until('the answer', () => decided().length === 1)
const [first] = decided()
assert.deepEqual([first.id, first.approve, first.target], [request, true, target])
await until('it is said', async () => (await on(said)).includes('Approved'))
picture('approved')

// The next request comes while the app is closed.
shell('input keyevent KEYCODE_HOME')
await sleep(21_000)
look()
await until('a notification', () => notified() && shell('dumpsys notification --noredact').includes('Publish shop 1.0'))
shell(`am force-stop ${APP}`)
shell(`am start -W -n ${APP}/.MainActivity`)
on = await page()
await until('still paired after a restart', () => on(has('.card.warn')))
await until('the notification is gone', () => !notified())
picture('restarted')

// A refusal needs no screen lock.
await on(`document.querySelector('[data-key^=deny]').click()`)
await until('the refusal', () => decided().length === 2)
assert.equal(decided()[1].approve, false)
await until('nothing waits', () => on(`document.querySelectorAll('.card.warn').length === 0`))
picture('nothing-waits')

await on(`window.confirm = () => true; ${press('leave-computer')}`)
await until('disconnected', () => on(has('[data-key=scan]')))
assert.ok(readFileSync(heard, 'utf8').trim().endsWith('CHANGED'), 'the computer has let go of the phone')
console.log('the app on a device: all passed')
process.exit(0)
