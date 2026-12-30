import test from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'

test('the packaged webview can display the bundled mark without loading remote images', () => {
  const config = JSON.parse(readFileSync(new URL('./tauri.conf.json', import.meta.url), 'utf8'))
  const sources = config.app.security.csp.split(';').map(part => part.trim().split(/\s+/))
  assert.deepEqual(sources.find(([key]) => key === 'img-src'), ['img-src', "'self'"])
  assert.match(readFileSync(new URL('../workbench/mark.svg', import.meta.url), 'utf8'), /<svg\b/)
})
