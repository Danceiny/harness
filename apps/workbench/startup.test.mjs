import test from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {runInNewContext} from 'node:vm'

function boot(load) {
  const frames = [], calls = [], classes = []
  const shell = {isConnected:true, classList:{add:name=>classes.push(name)}}
  const status = {}
  let timeout, fallback
  const code = readFileSync(new URL('./startup.js',import.meta.url),'utf8')
  runInNewContext(code.replace("import('./app.js')",'load()'), {
    document:{getElementById:id=>id==='startup'?shell:status},
    window:{addEventListener(){},__TAURI__:{core:{invoke:async name=>calls.push(name)}}},
    location:{protocol:'tauri:'}, navigator:{language:'zh'},
    requestAnimationFrame:fn=>frames.push(fn),
    setTimeout:(fn,ms)=>{if(ms===750) fallback=fn; else timeout=fn},clearTimeout:()=>{timeout=null},load
  })
  return {frames,calls,classes,status,fallback,delay:()=>timeout?.()}
}

test('native cover waits for a frame but never for a blocked board',()=>{
  const ui=boot(()=>new Promise(()=>{}))
  ui.frames.shift()()
  assert.deepEqual(ui.calls,[])
  ui.frames.shift()()
  assert.deepEqual(ui.calls,['startup_metric','startup_painted'])
  ui.delay()
  assert.deepEqual(ui.classes,['delayed'])
  assert.match(ui.status.textContent,/重新加载/)
})

test('failed import offers immediate recovery and keeps its reason',async()=>{
  const ui=boot(()=>Promise.reject(new Error('missing')))
  await Promise.resolve()
  ui.delay()
  assert.deepEqual(ui.classes,['delayed'])
  assert.match(ui.status.textContent,/失败/)
})

test('a background window can hand off without animation frames',()=>{
  const ui=boot(()=>new Promise(()=>{}))
  ui.fallback()
  ui.frames.shift()()
  ui.frames.shift()()
  assert.deepEqual(ui.calls,['startup_metric','startup_painted'])
})
