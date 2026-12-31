// Node 24+. Exercise the literal command dispatched to the workspace terminal.
import {commands, digest} from './src/commands.ts'
import {demo} from './src/demo.ts'
import {revision} from './src/version.ts'
import {strict as assert} from 'node:assert'
import {execFileSync} from 'node:child_process'
import {mkdtempSync, readdirSync, readFileSync, rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
assert.equal(demo, readFileSync(new URL('./handoff.sh', import.meta.url), 'utf8'))
assert.ok(!commands.demo.includes('\n'))
// The demo installs the plugin's own revision and checks the digest the panel trusts.
assert.ok(demo.includes('raw.githubusercontent.com/Danceiny/harness/' + revision + '/install.sh'), 'Pin the demo to ' + revision)
assert.ok(demo.includes(digest), 'Use the installer digest from src/commands.ts')
const root = mkdtempSync(join(tmpdir(), 'orca demo '))
try {
  const env = {HOME:root, HARNESS_HOME:join(root,'keep'), PATH:'/usr/bin:/bin:/usr/sbin:/sbin'}
  const run = () => execFileSync('/bin/sh', ['-ec', commands.demo], {
    cwd:root, env, encoding:'utf8', stdio:'pipe', timeout:180000
  })
  assert.throws(() => execFileSync('/bin/sh', ['-s'], {input:demo, cwd:root, env, stdio:'pipe'}), /Install the full Harness CLI first/)
  if (!process.argv.includes('--download')) env.PATH = process.env.PATH
  const output = run()
  assert.match(output, /Retry: 2 +Separate orders: 2/)
  assert.match(output, /Retry: 1 +Separate orders: 2/)
  const failed = output.match(/(E-[\w-]+)\)?\s+FAIL/)[1]
  assert.ok(output.split('2 / Switch')[1].includes(failed))
  assert.match(output, /(E-[\w-]+)\)?\s+PASS/)
  assert.match(output, /Still open: concurrent requests/)
  assert.deepEqual(readdirSync(root), [])
  console.log(output)
} finally { rmSync(root, {recursive:true, force:true}) }
