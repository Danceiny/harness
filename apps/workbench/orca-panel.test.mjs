import assert from 'node:assert/strict'
import { test } from 'node:test'
import { orcaDesk } from './orca-panel.js'
import { attentionMemory } from './attention.js'

const flush = () => new Promise(resolve=>setImmediate(resolve))
function host() {
  let context = { workspaceId:'w1' }, changed
  const store = new Map([['unrelated','ignore']])
  return {
    locale:'zh-TW', store,
    focus(next, emit=true) {
      context = next
      if (emit) changed({ context })
    },
    on(event, fn) {
      assert.equal(event,'workspace.changed')
      changed = fn
      fn({context})
    },
    host:{ async call(name, {key, value}={}) {
      if (name==='workspace.readContext') return context
      if (name==='storage.keys') return { keys:[...store.keys()] }
      if (name==='storage.get') {
        assert.notEqual(key,'unrelated')
        return { value:store.get(key) }
      }
      if (name==='storage.set') { store.set(key,value); return { ok:true } }
      throw Error(name)
    } },
  }
}

test('no worker call without the host and a focused workspace',async()=>{
  const orca=host()
  const desktop=await orcaDesk(orca,assert.fail,assert.fail)
  orca.focus(null)
  await assert.rejects(desktop.core.invoke('board'),{kind:'workspace'})
  const outside=await orcaDesk(undefined,assert.fail,assert.fail)
  await assert.rejects(outside.core.invoke('board'),{kind:'host'})
})

test('a changed context rejects late replies and never rebinds a stale draft',async()=>{
  const orca=host()
  let switches=0, requests=0
  const desktop=await orcaDesk(orca,()=>switches++,async(command,args,id)=>{
    requests++
    assert.equal(id,'w1')
    if (command==='board') return {ok:true,value:'board'}
    orca.focus({workspaceId:'w2'},false)
    return {ok:true,value:'stale'}
  })
  assert.equal(await desktop.core.invoke('board'),'board')
  orca.focus({workspaceId:'w1',terminals:[]})
  assert.equal(desktop.expired,false)
  await assert.rejects(desktop.core.invoke('team'),{kind:'switched'})
  orca.focus({workspaceId:'w1'})
  await assert.rejects(desktop.core.invoke('team'),{kind:'switched'})
  assert.equal(requests,2)
  assert.equal(switches,1)
})

test('worker errors reach Desktop unchanged, context loss blocks the next write',async()=>{
  const orca=host()
  let calls=0, switches=0
  const desktop=await orcaDesk(orca,()=>switches++,async()=>{
    calls++
    return {ok:false,error:{kind:'missing',text:'no runtime'}}
  })
  await assert.rejects(desktop.core.invoke('board'),{kind:'missing',text:'no runtime'})
  orca.focus(null)
  assert.equal(switches,1)
  await assert.rejects(desktop.core.invoke('team'),{kind:'switched'})
  assert.equal(calls,1)
})

test('only settings and bounded, per-person reading hints survive a panel reload',async()=>{
  const orca=host()
  const {storage}=await orcaDesk(orca,assert.fail)
  const engineer={id:'reviewer',home:'/private'}
  const item={key:'private-id',title:'private-title',attention:{project:'private-project'}}
  const memory=attentionMemory(storage,engineer)
  storage.setItem('token','private-token')
  storage.setItem('lang','zh')
  storage.setItem('lang','en')
  storage.setItem('seconds-per-decision','15')
  memory.ask(item,'delivery')
  memory.read(item)
  await flush()
  assert.doesNotMatch(JSON.stringify([...orca.store]),/private|reviewer/)
  const restored=(await orcaDesk(orca,assert.fail)).storage
  assert.equal(restored.getItem('lang'),'en')
  assert.equal(restored.getItem('seconds-per-decision'),'15')
  assert.equal(attentionMemory(restored,engineer).change(item),'same')
  assert.equal(attentionMemory(restored,{...engineer,id:'other'}).change(item),'new')
  assert.equal(restored.getItem('token'),null)
})

test('an unavailable plugin store falls back to memory',async()=>{
  const orca=host()
  orca.host.call=async()=>{throw Error('denied')}
  const {storage}=await orcaDesk(orca,assert.fail)
  storage.setItem('lang','en')
  await flush()
  assert.equal(storage.getItem('lang'),'en')
})
