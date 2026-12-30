import test from 'node:test'
import assert from 'node:assert/strict'
import {mkdtempSync, mkdirSync, rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {links} from './src/links.mjs'

const row = {id:'T-1',root:'/work',project_name:'project',title:'Delivery (PR #21)',block_revision:'latest'}
const board = {open:[row],closed:[]}
const selected = {id:row.id,session:'one',tree:'repo::/work'}
const chat = {kind:'chat',orcaSessionId:'orca_session_id:one',worktreeId:selected.tree}
const error = text => value => value.kind==='failed' && value.text===text

// Only the injected executor sees these requests, including every send.
function local(agents=[chat]) {
  const calls = []
  const replies = {list:{agents},send:{accepted:true},read:{...chat,entries:[]}}
  const execute = async (name,args) => {
    assert.equal(name,'orca')
    assert.equal(args[0],'agent')
    assert.deepEqual(args.slice(-3),['--environment','local','--json'])
    calls.push(args.slice(1,-3))
    const result = replies[args[1]]
    if (result instanceof Error) throw result
    return JSON.stringify({ok:true,result})
  }
  return {calls,replies,invoke:(command,args=selected,data=board)=>links(command,args,data,execute)}
}

test('only listed tasks expose chats, and the exact worktree sorts first',async()=>{
  const env = local([
    {...chat,orcaSessionId:'other',worktreeId:'repo::/work-other'},
    {...chat,kind:'terminal'}, {...chat,orcaSessionId:'invalid:name'},
    {...chat,title:'My task',transcript:'private'},
  ])
  for (const data of [null,{open:[]},{open:[{...row,root:'relative'}]}])
    await assert.rejects(env.invoke('orca_chats',selected,data),error('stale'))
  assert.deepEqual(env.calls,[])
  const found = await env.invoke('orca_chats',{id:row.id})
  assert.deepEqual(found.chats.map(c=>[c.id,c.matched]),[['one',true],['other',false]])
  assert.equal(found.chats[0].title,'My task')
  assert.ok(!JSON.stringify(found).includes('private'))
  assert.deepEqual(env.calls,[['list']])
})

test('read validates the history address and limits disclosure to messages and activity counts',async()=>{
  const env = local()
  const entries = [
    ...Array.from({length:10},(_,i)=>({kind:'message',role:'assistant',text:String(i)})),
    {kind:'tool',state:'completed'},
    {kind:'message',role:'user',text:'pending',other:'private'},
    {kind:'tool',state:'running',text:'private'},{kind:'tool',state:'completed',args:'private'},
    {kind:'message',role:'system',text:'private'},{kind:'message',role:'assistant',text:'  '},
  ]
  env.replies.read = {...chat,state:'working',entries}
  const history = await env.invoke('orca_read')
  assert.equal(history.entries.length,8)
  assert.equal(history.entries[0].text,'3')
  assert.deepEqual(history.entries.at(-1),{role:'user',text:'pending'})
  assert.equal(history.tools,2)
  assert.equal(history.running,1)
  assert.ok(!JSON.stringify(history).includes('private'))
  assert.deepEqual(env.calls,[['list'],['read','orca_session_id:one','--limit','100']])
  env.replies.read.orcaSessionId = 'other'
  await assert.rejects(env.invoke('orca_read'),error('changed'))
  env.replies.list = {agents:[]}
  await assert.rejects(env.invoke('orca_read'),error('changed'))
  assert.deepEqual(env.calls.at(-1),['list'])
})

test('a shortcut needs a sole exact match on the open task and an untruncated fresh list',async()=>{
  const args = {...selected,text:'Check blockers',direct:true}
  const env = local()
  await assert.rejects(env.invoke('orca_send',args,{open:[],closed:[row]}),error('stale'))
  for (const list of [
    {agents:[]},{agents:[chat],truncated:true},
    {agents:[chat,{...chat,orcaSessionId:'other'}]},
    {agents:[{...chat,worktreeId:'repo::/work-other'}]},
    {agents:[chat,{...chat,worktreeId:'repo::/ambiguous'}]},
  ]) {
    env.replies.list = list
    await assert.rejects(env.invoke('orca_send',args),error('changed'))
  }
  assert.ok(env.calls.every(c=>c[0]==='list'))
  env.replies.list = {agents:[chat]}
  assert.equal(await env.invoke('orca_send',args),null)
  assert.deepEqual(env.calls.slice(-2),[['list'],['send','orca_session_id:one',args.text]])
})

test('manual selection preserves the chosen chat, argument boundaries and uncertain delivery',async()=>{
  const env = local([{...chat,worktreeId:'repo::/different'}])
  const args = {...selected,tree:'repo::/different',text:"核对\n'$(echo no)'"}
  for (const text of ['--now',' ','a\0b','你'.repeat(5334),null])
    await assert.rejects(env.invoke('orca_send',{...args,text}),error('invalid'))
  assert.deepEqual(env.calls,[])
  await assert.rejects(env.invoke('orca_send',{...args,direct:true}),error('changed'))
  env.replies.send = {requestId:'req'}
  assert.equal(await env.invoke('orca_send',args),null)
  assert.deepEqual(env.calls.at(-1),['send','orca_session_id:one',args.text])
  for (const receipt of [new Error('timeout'),{}, {accepted:false}, {accepted:true,orcaSessionId:'other'}]) {
    env.calls.length = 0
    env.replies.send = receipt
    await assert.rejects(env.invoke('orca_send',args),error('uncertain'))
    assert.deepEqual(env.calls.map(c=>c[0]),['list','send'])
  }
})

function checkout(t) {
  const root = mkdtempSync(join(tmpdir(),'harness-links-'))
  t.after(()=>rmSync(root,{recursive:true,force:true}))
  mkdirSync(join(root,'.git'))
  return {...row,root}
}

const request = {id:row.id,number:21,revision:'latest'}
test('a GitHub lookup uses an explicit PR on the displayed revision and the local origin only',async t=>{
  const item = checkout(t)
  const calls = []
  const lookup = (args=request,task=item) => links('check_merge',args,{open:[task],closed:[]},async(tool,argv)=>{
    calls.push([tool,...argv])
    return tool==='git'?'git@github.com:owner/project.git\n':'{"number":21,"state":"MERGED","title":"private"}'
  })
  for (const args of [{...request,number:22},{...request,revision:'old'},{...request,id:'T-2'}])
    assert.equal(await lookup(args),null)
  for (const title of ['Issue #21','PR #21 / PR #22','PR #210'])
    assert.equal(await lookup(request,{...item,title}),null)
  assert.deepEqual(calls,[])
  const result = await lookup(request,{...item,title:'private',previous_block:{need:'PR #21'}})
  assert.deepEqual(result,{repo:'owner/project',number:21,state:'MERGED'})
  assert.deepEqual(calls,[
    ['git','-C',item.root,'config','--local','--no-includes','--get','remote.origin.url'],
    ['gh','pr','view','21','--repo','github.com/owner/project','--json','state,number'],
  ])
})

test('missing, ambiguous or unrelated origins and malformed GitHub answers give no verdict',async t=>{
  const first = checkout(t), second = checkout(t)
  const retired = {...row,root:join(first.root,'retired')}
  const data = {open:[retired],closed:[{...first,id:'T-2'},{...second,id:'T-3'}]}
  let queries = 0
  const lookup = (a,b=a,reply='{"number":21,"state":"OPEN"}') =>
    links('check_merge',request,data,async(tool,argv)=>{
      if (tool==='git') return argv[1]===first.root?a:b
      queries++
      return reply
    })
  const url = 'https://github.com/owner/project'
  for (const bad of ['','https://other/owner/project','https://github.com/owner/other',
    'https://github.com/../project',url+'?x',url+'/extra'])
    assert.equal(await lookup(bad),null)
  assert.equal(await lookup(url,'git@github.com:other/project.git'),null)
  assert.equal(queries,0)
  for (const reply of ['not JSON','{"number":21,"state":"OTHER"}','{"number":22,"state":"OPEN"}'])
    assert.equal(await lookup(url,url,reply),null)
  assert.deepEqual(await lookup(url,'ssh://git@github.com/owner/project.git'),
    {repo:'owner/project',number:21,state:'OPEN'})
})

test('a merge check binds the displayed request, repo, head and actual merge receipt',async()=>{
  const head='a'.repeat(40)
  const request={id:'R-1',digest:'revision',merge_target:{repo:'owner/project',number:21,head}}
  const args={requestId:request.id,digest:request.digest,number:22,repo:'other/project'}
  const data={requests:[request]}
  const response={url:'https://github.com/owner/project/pull/21',number:21,state:'MERGED',
    headRefOid:head,mergedAt:'2026-12-31T00:00:00Z',mergeCommit:{oid:'b'.repeat(40)}}
  const calls=[]
  const lookup=(input,changes={})=>links('check_merge',input,data,async(tool,argv)=>{
    calls.push([tool,...argv])
    return JSON.stringify({...response,...changes})
  })
  assert.equal(await lookup({...args,digest:'old'}),null)
  assert.equal(calls.length,0)
  for(const change of [{headRefOid:'b'.repeat(40)},{url:'another'},{mergedAt:null},{mergeCommit:null},{number:22}])
    assert.equal(await lookup(args,change),null)
  assert.deepEqual(await lookup(args),{repo:'owner/project',number:21,state:'MERGED',head})
  assert.deepEqual(calls[0].slice(0,6),['gh','pr','view','21','--repo','github.com/owner/project'])
})
