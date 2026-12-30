import assert from 'node:assert/strict'
import { test } from 'node:test'
import { management, mergeTarget, deskRows, outcomes, portfolio, attentionMemory, resumeText } from './attention.js'

const storage=new Map()
const local={getItem:key=>storage.get(key),setItem:(key,v)=>storage.set(key,v)}
const path='建设供应商能力 / 美团接入'
const t=(id,details={})=>({id,title:id,state:'active',attention:{project:path},...details})
const data={
  open:[t('trial',{goal:'决定是否试单'}),t('deal',{blocked:{need:'结算周期待确认'},attention:{project:path,personal:true}}),
    t('api',{attention:{project:path,commitment:'2030-01-04T10:00:00Z'}}),
    t('run',{parent:'api',lineage_kind:'fork',attention:null}),t('query',{parent:'api',lineage_kind:'inquiry'})],
  closed:[],requests:[{id:'R-1',task:'run',what:'访问试单账号'}],asks:[{id:'A-1',who:'user',task:'deal'}]
}
test('project → integration → owned outcome → execution without swallowing a decision',()=>{
  const m=attentionMemory(local,{id:'CEO'})
  const rows=deskRows(data,{scope:'tracking'})
  const [company]=portfolio(rows,'',m)
  assert.equal(company.title,'建设供应商能力')
  assert.equal(company.items.length,4)
  assert.equal(company.lead.id,'deal')
  assert.equal(company.deadline,'2030-01-04T10:00:00Z')
  const [integration]=portfolio(company.items,company.title,m)
  assert.equal(integration.title,'美团接入')
  const tasks=portfolio(integration.items,path,m)
  assert.equal(tasks.find(t=>t.id==='api').steps[0].id,'run')
  assert.deepEqual(deskRows(data,{scope:'attention'}).map(t=>t.id),['R-1','A-1'])
  assert.equal(deskRows(data,{scope:'tracking',query:'run'})[0].id,'run')
  assert.equal(deskRows(data,{scope:'tracking',raw:true}).length,5)
})
test('expired public work replaces the author reminder exactly once',()=>{
  const work={...data,requests:[],asks:[]}
  const c={kind:'shared',task:'deal',initiated:true,claim:{status:'open'}}
  const list=extra=>deskRows(work,{scope:'attention',extra})
  assert.equal(list([])[0].id,'deal')
  assert.equal(list([c]).length,0)
  assert.equal(list([{...c,actionable:true}]).length,1)
  assert.equal(list([{...c,claim:{status:'claimed'}}]).length,0)
})
test('follow-ups adapt per person and project, ignore double taps and expire',()=>{
  const m=attentionMemory(local,{id:'dev'})
  const [trial,deal,api]=outcomes(data)
  const at=Date.now()
  m.ask(trial,'evidence',at)
  m.ask(trial,'evidence',at+1000)
  assert.equal(m.prefer(deal),'')
  m.ask(api,'evidence',at+2000)
  assert.equal(attentionMemory(local,{id:'dev'}).prefer(deal),'evidence')
  assert.equal(m.prefer(t('travel',{attention:{project:'财务'}})),'')
  assert.equal(m.prefer(deal,[],at+31*86400000),'')
  const other=attentionMemory(local,{id:'lead'})
  assert.equal(other.prefer(deal),'')
  assert.equal(other.prefer(deal,[{...trial,interests:['risk','risk']}]),'risk')
  assert(!JSON.stringify([...storage]).includes(path))
})
test('seen judgments survive refresh but expire on material changes',()=>{
  const m=attentionMemory(local,{id:'finance'})
  const api=outcomes(data)[2]
  m.read(api)
  assert.equal(m.change({...api,updated:'later'}),'same')
  assert.equal(m.change({...api,blocked:{need:'核实报价'}}),'changed')
  assert.equal(m.change({...api,attention:{...api.attention,commitment:''}}),'changed')
  assert.equal(m.change({...api,escalation:{why:'系统重试'}}),'changed')
  assert.equal(attentionMemory(local,{id:'CEO'}).change(api),'new')
})
test('unknown parents, inquiries and cycles remain visible',()=>{
  const open=[t('a',{parent:'b',attention:null}),t('b',{parent:'a',attention:null}),t('orphan',{parent:'x',attention:null})]
  assert.equal(deskRows({...data,open},{scope:'tracking'}).length,3)
})
test('a changed queue decision is visible and the old next step stays historical',()=>{
  const m=attentionMemory(local,{id:'queue'})
  const row={...t('T-review'),key:'open:T-review',state:'queued',queue_action:'wait',queue_until:'2030-01-04T10:00:00Z'}
  m.read(row)
  assert.equal(m.change({...row}),'same')
  assert.equal(m.change({...row,queue_action:'observe'}),'changed')
  const text=resumeText(row,{compact:{next:'Run the original job'}},'',(_,en)=>en)
  assert.match(text,/Wait until 2030-01-04T10:00:00Z/)
  assert.match(text,/Previous note · Run the original job/)
  assert.doesNotMatch(text,/Next · Run/)
})
test('compact keeps full pointers, distinguishes old evidence and signals overflow',()=>{
  const doc={path:'/work/交接.md',compact:{next:'复核',decisions:'先试三家',open:Array.from({length:10},(_,i)=>({id:'D'+i,text:'item'}))},
    acceptance:{items:[{id:'D0',evidence:'E-123'}]}}
  const text=resumeText(t('T-review'),doc,'Auth: pending',zh=>zh)
  for (const word of ['T-review','交接.md','先试三家','Auth: pending','复核','D7','另有 2','历史证据','E-123']) assert(text.includes(word))
  assert(!text.includes('D9'))
})

test('one project per row, blockers first, then changes, with explicit order respected',()=>{
  const m=attentionMemory(local,{id:'reader'})
  const row=(title,blocked)=>({key:title,title,attention:{project:title},blocked})
  const read=row('One'), fresh=row('Two'), risk=row('Three',{need:'confirm price'})
  m.read(read)
  m.read(risk)
  const rows=[read,fresh,risk]
  assert.deepEqual(portfolio(rows,'',m).map(g=>g.title),['Three','Two','One'])
  assert.deepEqual(portfolio(rows,'',m,'recent').map(g=>g.title),['One','Two','Three'])
  const newRisk={...risk,key:'new',blocked:{need:'confirm terms'}}
  assert.equal(portfolio([risk,newRisk],'',m)[0].lead.key,'new')
})

test('an execution deadline does not promise delivery for the project',()=>{
  const m=attentionMemory(local,{id:'scheduler'})
  const [project]=portfolio([{...t('run'),key:'run',deadline:'2026-12-29T13:50:00Z'}],'',m)
  assert.equal(project.deadline,undefined)
})

const offer = {
  id:'B-1', task:'api', question:'Delay?', options:['Yes','No'],
  due:'2030-01-02T12:00:00Z', revision:'v1', status:'pending'
}
const reviewBoard = {
  ...data,
  open:[t('api',{harm:'now'}),t('pr',{title:'PR #41',block_revision:'a'}),t('reminder',{attention:{personal:true}})],
  requests:[{id:'R-merge',also:['R-copy'],digest:'merge',merge_target:{repo:'owner/app',number:41},command:'gh pr merge 41 -R owner/app --squash',task:'pr'}],
  asks:[], business_decisions:[offer]
}
const classify = state => management(reviewBoard,{merges:new Map([['R-merge',{repo:'Owner/App',state,number:41}]])})
test('only questions for the person count; execution, risks and personal reminders stay separate',()=>{
  const business_decisions=[{...offer,id:'later',due:''},offer,...['accepted','claimed','succeeded','failed']
    .map(status=>({...offer,id:status,status}))]
  const {decisions,history,risks,unverified}=management({...reviewBoard,business_decisions})
  assert.deepEqual(decisions.map(d=>d.id),['B-1','later'])
  assert.deepEqual(history.map(d=>d.status),['accepted','claimed','succeeded','failed'])
  assert.deepEqual(risks.map(r=>r.id),['api'])
  assert.deepEqual(unverified.map(r=>r.id),['R-merge'])
})
test('verified matching open PR presents one CLI approval with every original source',()=>{
  const {decisions}=classify('OPEN')
  assert.equal(decisions.length,2)
  assert.deepEqual(decisions[1].also,['R-copy'])
  assert.equal(classify('MERGED').unverified.length,0)
  assert.equal(classify('MERGED').decisions.length,1)
  assert.equal(classify('CLOSED').unverified.length,1)
  for (const mismatch of [{number:41,repo:'other/app'},{number:42,repo:'owner/app'}]) {
    const result=management(reviewBoard,{merges:new Map([['R-merge',{...mismatch,state:'MERGED'}]])})
    assert.equal(result.unverified.length,1)
  }
})
test('an unrelated grant never disappears with a merged PR; ambiguous operations stay unverified',()=>{
  const requests = [...reviewBoard.requests,
    {id:'R-publish',task:'pr',command:'publish',digest:'other'},
    {id:'R-shell',task:'pr',command:'gh pr merge 41 && publish',digest:'shell'}]
  assert.equal(mergeTarget(requests[1]),null)
  const result=management({...reviewBoard,requests},{merges:new Map([['R-merge',{repo:'owner/app',number:41,state:'MERGED'}]])})
  assert.deepEqual(result.decisions.map(r=>r.id),['B-1','R-publish'])
  assert.deepEqual(result.unverified.map(r=>r.id),['R-shell'])
  assert.deepEqual(management({...reviewBoard,requests},{stale:true}).decisions,[])
})
test('active work, expired claims and unsent drafts are not new decisions',()=>{
  const extra=['claimed','expired'].map(status=>({
    key:'claim:'+status,kind:'shared',task:'api',actionable:true,initiated:true,
    claim:{status,owner:status==='claimed'?'alice':''}
  }))
  const asks=['asked','draft'].map(status=>({id:status,status,who:'user',task:'api'}))
  const result=management({...reviewBoard,asks},{extra})
  assert.deepEqual(result.decisions.map(row=>row.id),['B-1','asked'])
  assert.deepEqual(result.unverified.map(row=>row.key),['request:R-merge','claim:expired'])
})
test('only the CLI-verified target can retire a wrapped merge request',()=>{
  const request=reviewBoard.requests[0]
  const merges=new Map([['R-merge',{repo:'owner/app',number:41,state:'MERGED'}]])
  const resolve=fields=>management({...reviewBoard,requests:[{...request,...fields}]},{merges})
  const command='cd /tmp/demo && timeout 60 gh pr merge 41 --repo owner/app --merge 2>&1 | tail -3'
  assert.equal(resolve({command}).unverified.length,0)
  for(const fields of [
    {command,merge_target:undefined},
    {command:'gh pr merge 41 -R owner/app --delete-branch',merge_target:{}},
    {command,merge_target:{...request.merge_target,head:'a'.repeat(40)}}
  ]) assert.deepEqual(resolve(fields).unverified.map(r=>r.id),['R-merge'])
})
