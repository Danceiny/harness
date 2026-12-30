import assert from 'node:assert/strict'
import { test } from 'node:test'
import { orcaPanel } from './orca.js'

const task={id:'task',title:'Check receipts',root:'/work'}
const chat={id:'chat',tree:'repo::/work',matched:true,title:'Receipts'}
const tick=()=>new Promise(resolve=>setImmediate(resolve))

// Exercise the real control handlers without an Orca installation or network.
function setup(t, listing, read, row=task) {
  const sent=[]
  const el=(tag,props,...children)=>({
    tag,props,children,isConnected:true,events:{},
    addEventListener(name,fn){this.events[name]=fn},
    showModal(){this.open=true},
    close(){this.open=false;this.events.close()},
    querySelector(){return {}},
    replaceChildren(...nodes){this.children=nodes}
  })
  const button=(key,label,click,props)=>({...el('button',props,label),key,click})
  const previous=globalThis.document
  let modal
  globalThis.document={body:{append(node){modal=node}}}
  t.after(()=>{globalThis.document=previous})
  const panel=orcaPanel({el,button,tr:(_,en)=>en,icon:()=>'',invoke:async(cmd,args)=>{
    if(cmd==='orca_chats')return listing()
    if(cmd==='orca_read')return read(args)
    assert.equal(cmd,'orca_send')
    sent.push(args)
    throw 'uncertain'
  }})
  return {sent,modal,panel,bar:panel.controls(row)}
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
    assert.equal(find(bar,'orca-progress'),undefined)
    assert.ok(find(bar,'orca-view')||find(bar,'orca-detect'))
    assert.equal(sent.length,0)
  })
})
test('the board and chat offer only permitted queue shortcuts',async t=>{
  for(const queue_action of ['shared','wait','review','plan','blocked','confirm','observe','execute']) {
    await t.test(queue_action, async t=>{
      const {bar,modal,sent}=setup(t,()=>({chats:[chat]}),()=>({entries:[]}),{...task,queue_action})
      t.after(()=>modal.close())
      await tick()
      const next=queue_action==='execute'?'Continue':queue_action==='observe'?'Review now':undefined
      assert.equal(find(bar,'direct-2')?.children[0],next)
      assert.ok(find(bar,'orca-progress'))
      await find(bar,'orca-view').click()
      assert.equal(find(modal,'draft-2')?.children[0],next)
      assert.equal(sent.length,0)
      if(queue_action==='observe'){
        await find(bar,'direct-2').click()
        assert.match(sent[0].text,/follow-up only/)
      }
    })
  }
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

function contents(node){
  if(typeof node==='string')return node
  return node?.textContent || (node?.children||[]).flat().map(contents).join(' ')
}
test('progress reads existing records, auto-refreshes and stops on close without sending',async t=>{
  t.mock.timers.enable({apis:['setTimeout']})
  let reads=0,complete
  const {bar,modal,sent}=setup(t,()=>({chats:[chat]}),args=>{
    assert.equal(args.session,chat.id)
    reads++
    if(reads===1)return {state:'working',entries:[{role:'assistant',text:'before'},{role:'user',text:'question'}]}
    if(reads===2)return new Promise(resolve=>{complete=resolve})
    throw 'unavailable'
  })
  await tick()
  await find(bar,'orca-progress').click()
  await tick()
  assert.equal(find(modal,'orca-send'),undefined)
  assert.match(contents(modal),/Previous reply.*before/)
  assert.match(contents(modal),/No reply/)
  t.mock.timers.tick(5000)
  await tick()
  t.mock.timers.tick(30000)
  assert.equal(reads,2)
  complete({entries:[{role:'assistant',text:'now ready'}]})
  await tick()
  assert.match(contents(modal),/Latest reply.*now ready/)
  t.mock.timers.tick(12000)
  await tick()
  assert.equal(reads,3)
  assert.match(contents(modal),/now ready/)
  modal.close()
  t.mock.timers.tick(60000)
  assert.equal(reads,3)
  assert.deepEqual(sent,[])
})

test('a draft fills the editor and sends nothing until the person confirms',async t=>{
  t.mock.timers.enable({apis:['setTimeout']})
  const {modal,sent,panel}=setup(t,()=>({chats:[chat]}),()=>({entries:[{role:'assistant',text:'ready'}]}))
  await tick()
  const opening=panel.draft(task,'「Check receipts」 These checks are still open. Do not approve or publish for me:\n- D2 Tests pass')
  for (let i = 0; i < 8; i++) await tick()
  assert.deepEqual(sent,[], 'opening a draft never sends')
  const editor=modal.children.at(-1).children.find(el=>el.tag==='textarea')
  assert.ok(editor,'the draft is placed in the message editor')
  assert.match(editor.value,/Check receipts/)
  assert.match(editor.value,/D2 Tests pass/)
  assert.equal(find(modal,'orca-send').disabled,false,'the person presses Send')
  await opening
  modal.close()
  modal.close()
})

test('an old read cannot update a different chat or restart its poller',async t=>{
  t.mock.timers.enable({apis:['setTimeout']})
  const other={...chat,id:'other',matched:false}
  let finish
  const reads=[]
  const {bar,modal,sent}=setup(t,()=>({chats:[chat,other]}),args=>{
    reads.push(args.session)
    if(args.session===chat.id)return new Promise(resolve=>{finish=resolve})
    return {entries:[{role:'assistant',text:'second chat'}]}
  })
  await tick()
  await find(bar,'orca-view').click()
  await tick()
  find(modal,'orca-change').click()
  find(modal,'chat-other').click()
  await tick()
  const draft=modal.children.at(-1).children.find(el=>el.tag==='textarea')
  draft.value='keep me'
  finish({entries:[{role:'assistant',text:'old response'}]})
  await tick()
  t.mock.timers.tick(12000)
  await tick()
  assert.deepEqual(reads,['chat','other','other'])
  assert.match(contents(modal),/second chat/)
  assert.doesNotMatch(contents(modal),/old response/)
  assert.equal(draft.value,'keep me')
  assert.deepEqual(sent,[])
  modal.close()
})
