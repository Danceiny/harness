import {test} from 'node:test'
import assert from 'node:assert/strict'
import {workbench} from './src/workbench.mjs'

function board() {
  return {
    schema:'harness.board/v1', engineer:{home:'/account'},
    open:[
      {id:'T-a',root:'/project',block_revision:'one',next_action:'check'},
      {id:'T-b',root:'/second',block_revision:'two',next_action:'check'}
    ],
    closed:[{id:'T-old',root:'/closed'}],
    requests:[{id:'R-a',digest:'shown',level:'red',target:'project'}]
  }
}
const reply = (value, code=0, stderr='') => ({stdout:JSON.stringify(value),code,stderr})
function fixture(...answers) {
  const calls = []
  const dispatch = workbench(async (argv, options) => {
    calls.push({argv,options})
    assert.ok(answers.length,'unexpected CLI call')
    const answer = answers.shift()
    if (answer instanceof Error) throw answer
    return answer
  })
  return {calls,dispatch}
}
const fail = {kind:'failed'}

test('uses the CLI board and impact views with fixed schemas, never infers usage from the board', async () => {
  const totals = {schema:'harness.impact/v1',days:7}
  const {dispatch,calls} = fixture(reply(board()),reply(totals),reply({...totals,days:30}),reply(totals))
  assert.deepEqual(await dispatch('board'),{board:board(),problem:null})
  assert.deepEqual(await dispatch('impact',{days:7,usage:false}),totals)
  await dispatch('impact',{days:30,usage:true})
  await assert.rejects(dispatch('impact',{days:30,usage:false}),fail)
  await assert.rejects(dispatch('impact',{days:365,usage:true}),fail)
  assert.deepEqual(calls.map(c=>c.options.view),['overview','impact7','usage30','impact30'])
  assert.ok(calls.every(c=>c.argv.join(' ')==='board --json'))
})

test('root and task identity come from the displayed board including changed evidence', async () => {
  const doc = {schema:'harness.evidence/v1',integrity:'changed'}
  const {dispatch,calls} = fixture(reply(board()),reply({schema:'harness.handoff/v1'}),reply(doc,1),reply({}))
  await assert.rejects(dispatch('handoff',{id:'T-a'}),fail)
  await dispatch('board')
  await assert.rejects(dispatch('handoff',{id:'T-other'}),fail)
  await assert.rejects(dispatch('evidence',{id:'E-1',root:'/project/subdir'}),fail)
  await assert.rejects(dispatch('evidence',{id:'--help',root:'/project'}),fail)
  await dispatch('handoff',{id:'T-old'})
  assert.deepEqual(calls.at(-1).argv,['handoff','--json','--task','T-old'])
  assert.equal(calls.at(-1).options.view,'detail')
  assert.deepEqual(await dispatch('evidence',{id:'E-1',root:'/closed'}),doc)
  assert.equal(calls.at(-1).options.cwd,'/closed')
  const stale = await dispatch('board')
  assert.equal(stale.problem.kind,'failed')
  await assert.rejects(dispatch('handoff',{id:'T-a'}),fail)
  assert.equal(calls.length,4)
})

test('team writes require confirmation, keep their payload on stdin, and invalidate the selection', async () => {
  const {dispatch,calls} = fixture(reply(board()),reply({task:'T-a'}),reply({task:'T-c'}))
  const team = input => dispatch('team',{input})
  await dispatch('board')
  for (const input of [
    {action:'capture'}, {action:'unknown',confirmed:true}, {action:'compact',task:'T-old'},
    {action:'checkpoint',task:'T-other',confirmed:true}, {action:'capture',title:'字'.repeat(22000),confirmed:true}
  ]) await assert.rejects(team(input),fail)
  await team({action:'compact',task:'T-a'})
  const input = {action:'capture',title:'untrusted --arg',confirmed:true}
  assert.equal((await team(input)).task,'T-c')
  assert.deepEqual(calls[2].argv,['desktop-team'])
  assert.deepEqual(calls[2].options.input,input)
  assert.equal(calls[2].options.channel,'desktop')
  await assert.rejects(team({action:'compact',task:'T-a'}),fail)
  assert.equal(calls.length,3)
})

test('a displayed decision requires the matching digest and typed target, and is dispatched once', async () => {
  const {dispatch,calls} = fixture(reply(board()),reply(null),reply(board()),reply(null))
  const decide = args => dispatch('decide',{id:'R-a',digest:'shown',approve:true,target:'project',...args})
  await dispatch('board')
  for (const wrong of [{id:'R-b'},{digest:'old'},{approve:'yes'},{target:'other'}])
    await assert.rejects(decide(wrong),fail)
  assert.equal(await decide({}),null)
  assert.deepEqual(calls[1],{argv:['auth','approve','--once','--shown=shown','--','R-a','project'],options:{channel:'desktop'}})
  await assert.rejects(decide({}),fail)
  await dispatch('board')
  await decide({approve:false})
  assert.deepEqual(calls[3].argv,['auth','deny','--shown=shown','--','R-a'])
  assert.equal(calls.length,4)
})

test('continue checks each displayed block revision and supports one submission per task in a batch', async () => {
  const {dispatch,calls} = fixture(reply(board()),reply({status:'sent'}),reply({status:'sent'}))
  await dispatch('board')
  const resume = (id,revision) => dispatch('continue_task',{id,revision})
  await assert.rejects(resume('T-a','old'),fail)
  await assert.rejects(resume('T-old','one'),fail)
  await resume('T-a','one')
  await assert.rejects(resume('T-a','one'),fail)
  await resume('T-b','two')
  assert.deepEqual(calls[1].argv,['delegate','--quiet','--task','T-a'])
  assert.deepEqual(calls.slice(1).map(c=>c.options.revision),['one','two'])
})

test('acceptance pins task root and revision and only refreshes the verdict without running checks', async () => {
  const {dispatch,calls} = fixture(reply(board()),reply('saved'),
    reply({schema:'harness.handoff/v1',acceptance:{accept:{revision:'next'}}}),reply({}))
  await dispatch('board')
  const accept = step => dispatch('accept',{step:{id:'T-a',revision:'seen',action:'attest',item:'D1',text:'proof',...step}})
  for (const bad of [{id:'T-old'},{item:'--help'},{text:' '},{revision:''},{action:'other'}])
    await assert.rejects(accept(bad),fail)
  assert.equal((await accept({root:'/wrong',review:'reviewed'})).ok,true)
  assert.deepEqual(calls[1].argv,['-C','/project','dod','attest','D1','--evidence=proof','--review=reviewed','--task=T-a'])
  assert.equal(calls[1].options.cwd,'/project')
  assert.equal(calls[1].options.shown,'seen')
  assert.equal(calls[1].options.channel,'desktop')
  assert.deepEqual(calls[3].argv,['-C','/project','dod','check','--no-run','--json','--task=T-a'])
  assert.equal(calls[3].options.shown,'next')
  await assert.rejects(accept({}),fail)
  assert.equal(calls.length,4)
})

test('a check with pending work is a verdict, a mismatched task is not', async () => {
  const {dispatch,calls} = fixture(reply(board()),reply({task:'T-a',done:false},1),reply(board()),reply({task:'T-b',done:true}))
  const check = () => dispatch('accept',{step:{id:'T-a',action:'check',revision:'seen'}})
  await dispatch('board')
  assert.deepEqual(await check(),{ok:false,text:''})
  assert.equal(calls[1].options.timeoutMs,3600000)
  await dispatch('board')
  await assert.rejects(check(),fail)
})

test('concurrent panels cannot submit the same action or recover a stale selection from a late read', async () => {
  let finish, read
  const blocked = new Promise(resolve=>{finish=resolve})
  const delayed = new Promise(resolve=>{read=resolve})
  const a = fixture(reply(board()),delayed,blocked)
  const b = fixture(reply(board()))
  const args = {input:{action:'capture',confirmed:true,title:'pending'}}
  await a.dispatch('board')
  await b.dispatch('board')
  const late = a.dispatch('board')
  const writing = a.dispatch('team',args)
  await assert.rejects(b.dispatch('team',args),fail)
  assert.equal(b.calls.length,1)
  finish(reply({task:'T-c'}))
  await writing
  read(reply(board()))
  assert.equal((await late).board,null)
  await assert.rejects(a.dispatch('handoff',{id:'T-a'}),fail)
})

test('a missing CLI or an older team grammar yields a real failure without invented data', async () => {
  const {dispatch,calls} = fixture(Object.assign(Error('missing'),{kind:'missing',text:'Install Harness CLI.'}),
    {code:2,stdout:'',stderr:"error: unrecognized subcommand 'desktop-team'"})
  const first = await dispatch('board')
  assert.equal(first.problem.kind,'missing')
  assert.equal(first.board,null)
  await assert.rejects(dispatch('team',{input:{action:'snapshot'}}),{kind:'old'})
  assert.equal(calls.length,2)
})

test('enrollment cannot be supplied as a team payload or report success after refusal', async () => {
  const {dispatch,calls} = fixture(reply(board()),reply({enabled:false}))
  await dispatch('board')
  await assert.rejects(dispatch('team',{input:{action:'enable',confirmed:true}}),fail)
  await assert.rejects(dispatch('setup_approvals'),{kind:'failed',text:/harness auth channel desktop/})
  if (process.platform === 'darwin') {
    assert.deepEqual(calls[1].argv,['desktop-team'])
    assert.deepEqual(calls[1].options.input,{action:'enable'})
  } else assert.equal(calls.length,1)
})

test('a saved confirmation returns before expensive verification, while the detail waits for fresh verdicts',async()=>{
  let finish
  const delayed = new Promise(resolve=>{finish=resolve})
  const detail = {schema:'harness.handoff/v1',acceptance:{accept:{revision:'next'}}}
  const {dispatch,calls}=fixture(reply(board()),reply('saved'),delayed,reply(board()),reply({}),reply(detail))
  await dispatch('board')
  const step={id:'T-a',revision:'seen',action:'attest',item:'D1',text:'proof'}
  assert.equal((await dispatch('accept',{step})).ok,true)
  await dispatch('board')
  await assert.rejects(dispatch('accept',{step}),fail)
  const result = dispatch('handoff',{id:'T-a'})
  assert.equal(calls.length,4)
  finish(reply(detail))
  assert.deepEqual(await result,detail)
  assert.equal(calls[4].options.shown,'next')
  assert.ok(calls[4].argv.includes('--no-run'))
  assert.equal(calls.filter(c=>c.argv.includes('attest')).length,1)
})

test('governance reads global state without a human channel and sends only an explicit, bounded selection', async () => {
  const doc = {schema:1, enabled:true, operations:[]}
  const {dispatch,calls} = fixture(reply(board()),reply(doc),reply({task:'T-x'}))
  const govern = input => dispatch('govern',{input})
  await dispatch('board')
  assert.deepEqual(await govern({action:'overview'}),doc)
  assert.deepEqual(calls[1].argv,['govern','overview','--json'])
  assert.equal(calls[1].options.channel,undefined)
  const input = {action:'history-promote',id:'H-2',revision:'seen',confirmed:true}
  for (const bad of [{action:'retention-purge'},{id:'../x'},{id:'x'.repeat(161)},{id:'G-2'},{revision:''},
    {confirmed:false},{confirmed:'yes'},{root:'/unrelated'}]) await assert.rejects(govern({...input,...bad}),fail)
  assert.deepEqual(await govern(input),{task:'T-x'})
  assert.deepEqual(calls[2].argv,['govern','history-promote','--request','-','--json'])
  assert.deepEqual(calls[2].options.input,{id:'H-2',revision:'seen'})
  assert.equal(calls[2].options.channel,'desktop')
  await assert.rejects(govern(input),fail) // stale board
  assert.equal(calls.length,3)
})

test('governance rejects unknown formats and failed CLI responses including stale revisions', async () => {
  const {dispatch} = fixture(reply(board()),reply({schema:2}),reply({schema:1},1,'stale'),
    reply({ok:true},1,'changed'))
  await dispatch('board')
  await assert.rejects(dispatch('govern',{input:{action:'overview'}}),fail)
  await assert.rejects(dispatch('govern',{input:{action:'overview'}}),{...fail,text:'stale'})
  await assert.rejects(dispatch('govern',{input:{action:'undo',id:'G-1',revision:'old',confirmed:true}}),
    {...fail,text:'changed'})
})

const selection = {id:'B-'+'a'.repeat(32),revision:'b'.repeat(32),choice:'--延期至明天'}
const proposal = {...selection,choice:'',options:[selection.choice,'取消'],status:'pending'}
const shownDecision = {...board(),channels:['desktop'],can_choose_business:true,business_decisions:[proposal]}
const accepted = {...selection,status:'accepted',receipt:'receipt-1'}

test('business decisions bind the displayed revision and option without granting authority',async()=>{
  const {dispatch,calls}=fixture(reply(shownDecision),reply(accepted))
  const choose = args=>dispatch('choose_decision',{...selection,...args})
  await assert.rejects(choose(),fail)
  await dispatch('board')
  for(const wrong of [{revision:'c'.repeat(32)},{id:'B-'+'d'.repeat(32)},{choice:'other'},{choice:42}])
    await assert.rejects(choose(wrong),fail)
  assert.deepEqual(await choose(),accepted)
  await assert.rejects(choose(),fail)
  assert.equal(calls.length,2)
  assert.deepEqual(calls[1],{argv:['decision','choose','--id',selection.id,'--revision',selection.revision,
    '--option='+selection.choice],options:{channel:'desktop'}})
})

test('lost and mismatched receipts require a fresh board and cannot replay an accepted choice',async()=>{
  for(const response of [new Error('timeout'),reply({...accepted,receipt:''}),reply({...accepted,choice:'取消'})]){
    const {dispatch,calls}=fixture(reply(shownDecision),response,reply({...shownDecision,business_decisions:[accepted]}))
    await dispatch('board')
    const choose=()=>dispatch('choose_decision',selection)
    await assert.rejects(choose())
    await assert.rejects(choose(),fail)
    await dispatch('board')
    await assert.rejects(choose(),fail)
    assert.equal(calls.filter(c=>c.argv[0]==='decision').length,1)
  }
})

test('the business decision bridge requires the enrolled channel',async()=>{
  const {dispatch,calls}=fixture(reply({...shownDecision,channels:[]}))
  await dispatch('board')
  await assert.rejects(dispatch('choose_decision',selection),{kind:'failed',text:/auth channel desktop/})
  assert.equal(calls.length,1)
})

test('channel enrollment alone cannot submit for a different owner',async()=>{
  const {dispatch,calls}=fixture(reply({...shownDecision,can_choose_business:false}))
  await dispatch('board')
  await assert.rejects(dispatch('choose_decision',selection),{kind:'failed',text:/identity/})
  assert.equal(calls.length,1)
})

test('batch control only passes confirmed typed selections to the desktop channel',async()=>{
  const {dispatch,calls}=fixture(reply(board()),reply({id:'B-a'}))
  await dispatch('board')
  const send=(request,confirmed=true)=>dispatch('govern',{input:{action:'batch',request,confirmed}})
  const start={command:'start',project:'alpha',request_id:'r-1'}
  await assert.rejects(send(start,false),fail)
  for(const bad of [{...start,project:'../x'},{...start,text:'untrusted'},{command:'review'},
    {command:'stop',id:'B-a',revision:-1},{command:'policy',project:'*',policy:null}]){
    await assert.rejects(send(bad),fail)
  }
  assert.deepEqual(await send(start),{id:'B-a'})
  assert.deepEqual(calls[1].argv,['govern','batch','--request','-','--json'])
  assert.deepEqual(calls[1].options.input,start)
  assert.equal(calls[1].options.channel,'desktop')
})
