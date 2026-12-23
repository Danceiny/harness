// Node 24+, launched from this folder. No inherited agent configuration.
import {commands} from './src/commands.ts'
import {execFileSync} from 'node:child_process'
import {dirname} from 'node:path'
const source = process.argv.includes('--source')
const env = { PATH:'/usr/bin:/bin:/usr/sbin:/sbin' }
if (source) {
  env.RUST_BIN = process.env.RUST_BIN || dirname(execFileSync('rustup',['which','cargo'],{encoding:'utf8'}).trim())
  env.CARGO_HOME = process.env.CARGO_HOME || process.env.HOME + '/.cargo'
}
execFileSync('/bin/sh',['smoke.sh',source ? commands.source : commands.release,commands.init], {env,stdio:'inherit'})
