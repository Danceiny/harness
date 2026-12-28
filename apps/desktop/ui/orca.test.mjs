import assert from 'node:assert/strict'
import { test } from 'node:test'
import { orcaPanel } from './orca.js'

const task={id:'task',title:'Check receipts',root:'/work'}
const chat={id:'chat',tree:'repo::/work',matched:true,title:'Receipts'}
const tick=()=>new Promise(resolve=>setImmediate(resolve))

// Exercise the real control handlers without an Orca installation or network.
function setup(t, listing) {
  const sent=[]
  const el=(tag,props,...children)=>({
    tag,props,children,isConnected:true,addEventListener(){},
    replaceChildren(...nodes){this.children=nodes}
  })
  const button=(key,label,click,props)=>({...el('button',props,label),key,click})
  const previous=globalThis.document
  globalThis.document={body:{append(){}}}
  t.after(()=>{globalThis.document=previous})
  const panel=orcaPanel({el,button,tr:(_,en)=>en,icon:()=>'',invoke:async(cmd,args)=>{
    if(cmd==='orca_chats')return listing()
    assert.equal(cmd,'orca_send')
    sent.push(args)
    throw 'uncertain'
  }})
  return {sent,bar:panel.controls(task)}
}
function find(node,key){
  if(node?.key===key)return node
  for(const child of node?.children?.flat()||[]){
    const found=find(child,key)
    if(found)return found
  }
}
test('no shortcut without a single verified local chat',async t=>{
  for(const [name,response] of Object.entries({
    absent:()=>{throw 'missing'},empty:()=>({chats:[]}),different:()=>({chats:[{...chat,matched:false}]}),
    ambiguous:()=>({chats:[chat,{...chat,id:'second'}]}),partial:()=>({chats:[chat],truncated:true})
  }))await t.test(name,async t=>{
    const {bar,sent}=setup(t,response)
    await tick()
    assert.equal(find(bar,'direct-0'),undefined)
    assert.ok(find(bar,'orca-view')||find(bar,'orca-detect'))
    assert.equal(sent.length,0)
  })
})
test('discovery never sends, one click dispatches once and uncertain delivery blocks repeats',async t=>{
  const {bar,sent}=setup(t,()=>({chats:[chat]}))
  await tick()
  assert.equal(sent.length,0)
  const action=find(bar,'direct-1')
  await Promise.all([action.click(),action.click()])
  assert.equal(sent.length,1)
  assert.equal(sent[0].direct,true)
  assert.equal(sent[0].session,chat.id)
  assert.equal(sent[0].tree,chat.tree)
  assert.ok(sent[0].text.includes(task.title))
  assert.equal(find(bar,'direct-1').props.disabled,true)
})
