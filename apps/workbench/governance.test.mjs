import assert from 'node:assert/strict'
import { test } from 'node:test'
import { governDesk } from './governance.js'

const merge = {id:'G-1', title:'Import checks', project:'atlas', kind:'merge', revision:'seen',
  active:true, reversible:true, tasks:['T-1','T-2'], reason:'These ask for the same import checks.', versions:{'T-1':'a','T-2':'b'}}
const learn = {...merge,id:'G-2',title:'Review scope',project:'beta',kind:'learn',scope:'project',text:'Check the upstream revision.'}
const compact = {...merge,id:'G-3',title:'Release notes',kind:'compact',scope:'task',text:'The release candidate still needs a review.'}
const item = {id:'H-1',project:'atlas',revision:'v1',title:'Check project settings',source:'session-a',turn:1,
  quote:'<img src=x onerror=alert(1)>Please check settings.',reason:'Not registered elsewhere.'}
const report = {
  schema:1, enabled:true, paused:false, operations:[merge,learn,compact], knowledge:[learn],
  stats:{tasks:45,projects:2,pending:5}, history:{sessions:62,states:{reviewed:54,pending:5},backlog:[item]},
  retention:{pins:{'E-1':'Keep'},last_preview:{protected_days:1,protected_bytes:4012,protected_sessions:0,
    eligible_days:4,eligible_bytes:51007,eligible_sessions:2}}, notices:[]
}
function fixture(send=()=>report) {
  const calls = []
  const el = (tag,props,...children)=>({tag,props,children:children.flat(Infinity).filter(v=>v || v===0)})
  const button = (key,label,onclick,props)=>el('button',{'data-key':key,onclick,...props},label)
  const desk = governDesk({
    el,button,tr:(zh,en)=>en,draw:()=>{},menu:()=>null,clock:String,board:()=>({open:[],closed:[]}),
    live:()=>true,stale:()=>false,wrong:e=>e.message,refresh:async()=>calls.push('refresh'),
    invoke:async req=>{calls.push(req);return send(req)}
  })
  const nodes = (root=desk.page())=>[root,...(root.children || []).flatMap(nodes)]
  const find = key=>nodes().find(n=>n.props?.['data-key']===key)?.props
  const click = key=>find(key).onclick()
  const text = ()=>nodes().filter(n=>typeof n==='string').join(' ')
  return {desk,calls,find,click,text}
}

test('project, backlog, summaries, knowledge and retention are independent read-only views',async()=>{
  const {desk,calls,find,click,text}=fixture()
  await desk.reload()
  assert.match(text(),/Import checks/)
  assert.doesNotMatch(text(),/Check project settings/)
  find('govern-project').onchange({target:{value:'beta'}})
  assert.match(text(),/Review scope/)
  assert.doesNotMatch(text(),/Import checks/)
  click('govern-tab-history')
  assert.doesNotMatch(text(),/Check project settings/)
  find('govern-project').onchange({target:{value:''}})
  assert.match(text(),/Check project settings/)
  assert.match(text(),/session-a/)
  assert.match(text(),/<img src=x/)
  click('govern-tab-compact')
  assert.match(text(),/release candidate/)
  assert.doesNotMatch(text(),/Review scope/)
  click('govern-tab-knowledge')
  assert.match(text(),/upstream revision/)
  click('govern-tab-retention')
  assert.match(text(),/4 days of evidence/)
  assert.match(text(),/2 sessions/)
  assert.match(text(),/E-1 Keep/)
  assert.equal(find('govern-retention-purge'),undefined)
  assert.deepEqual(calls,[{action:'overview'}])
})

test('the confirmed history revision is sent once, followed by authoritative rereads',async()=>{
  const {desk,calls,find,click}=fixture(req=>req.action==='overview'?report:{task:'T-new'})
  await desk.reload()
  click('govern-tab-history')
  click('govern-history-promote-H-1')
  const first = find('govern-history-promote-H-1-confirm')
  click('govern-tab-operations')
  await first.onclick()
  assert.equal(calls.length,1)
  click('govern-tab-history')
  click('govern-history-promote-H-1')
  const confirm = find('govern-history-promote-H-1-confirm')
  await Promise.all([confirm.onclick(),confirm.onclick()])
  assert.deepEqual(calls,[{action:'overview'},{action:'history-promote',id:'H-1',revision:'v1',confirmed:true},
    'refresh',{action:'overview'}])
})

test('queue decisions show their original scope and keep revision-bound undo',async()=>{
  const until='2030-01-04T10:00:00Z'
  const decision={...merge,kind:'queue',scope:'wait',text:until,tasks:['T-1']}
  const {desk,click,text,calls}=fixture(()=>({...report,operations:[decision]}))
  await desk.reload()
  assert.match(text(),/Queue decision/)
  assert.ok(text().includes('Wait until '+until))
  click('govern-undo-G-1')
  await click('govern-undo-G-1-confirm')
  assert.deepEqual(calls[1],{action:'undo',id:'G-1',revision:'seen',confirmed:true})
})

test('failed undo invalidates the old selection, shows the error and will not retry',async()=>{
  const {desk,calls,find,click,text}=fixture(req=>{
    if (req.action==='undo') throw Error('stale revision')
    return calls.length===1 ? report : {...report,operations:[{...merge,active:false}]}
  })
  await desk.reload()
  click('govern-undo-G-1')
  await click('govern-undo-G-1-confirm')
  assert.equal(find('govern-undo-G-1'),undefined)
  assert.match(text(),/stale revision/)
  assert.deepEqual(calls,[{action:'overview'},{action:'undo',confirmed:true,id:'G-1',revision:'seen'},
    'refresh',{action:'overview'}])
})

test('a changed account discards late results, and an unavailable overview stays unavailable',async()=>{
  let resolve
  const {desk,text}=fixture(()=>new Promise(r=>{resolve=r}))
  const read=desk.reload()
  desk.reset()
  resolve(report)
  await read
  assert.doesNotMatch(text(),/Import checks/)
  const invalid=fixture(()=>({...report,schema:3}))
  await invalid.desk.reload()
  assert.match(invalid.text(),/Incompatible governance data/)
  assert.doesNotMatch(invalid.text(),/Import checks/)
})

test('sources going stale suppress compact text and paused governance allows undo but no promotion',async()=>{
  const stale = {...compact,stale:true,text:'Withdrawn text'}
  const {desk,find,click,text}=fixture(()=>({...report,paused:true,operations:[stale]}))
  await desk.reload()
  assert.match(text(),/Source changed/)
  assert.doesNotMatch(text(),/Withdrawn text/)
  assert.equal(find('govern-undo-G-3').disabled,false)
  assert.equal(find('govern-tick'),undefined)
  click('govern-tab-compact')
  assert.match(text(),/No records/)
  click('govern-tab-history')
  assert.equal(find('govern-history-promote-H-1').disabled,true)
  assert.equal(find('govern-history-undo-H-1').disabled,false)
})

test('large histories are bounded and a project switch restarts at the first page',async()=>{
  const operations=Array.from({length:26},(_,i)=>({...merge,id:'G-'+i,title:'Record '+i}))
  const {desk,find,click,text}=fixture(()=>({...report,operations}))
  await desk.reload()
  assert.match(text(),/Record 0/)
  assert.doesNotMatch(text(),/Record 25/)
  click('govern-next')
  assert.doesNotMatch(text(),/Record 0/)
  assert.match(text(),/Record 25/)
  find('govern-project').onchange({target:{value:'atlas'}})
  assert.match(text(),/Record 0/)
  assert.doesNotMatch(text(),/Record 25/)
})

test('confirming a busy tick does not report a successful scan or silently retry',async()=>{
  const {desk,calls,click,text}=fixture(req=>req.action==='overview'?report:{busy:true})
  await desk.reload()
  click('govern-tick')
  await click('govern-tick-confirm')
  assert.match(text(),/batch is already running/)
  assert.deepEqual(calls,[{action:'overview'},{action:'tick',confirmed:true},'refresh',{action:'overview'}])
})

test('manual refresh picks up tasks created outside the workbench before reading their relationships',async()=>{
  const {desk,calls,click}=fixture()
  await desk.reload()
  await click('govern-refresh')
  assert.deepEqual(calls,[{action:'overview'},'refresh',{action:'overview'}])
})
