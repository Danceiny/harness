import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

import { counts, holds, mayAnswer, named, sorted, span, standing, verdict, waiting } from './model.js'
import { WORDS } from './words.js'

const item = (status, more = {}) => ({ id: status, text: status, source: 'task', status, evidence: '', why: '', waived_until: '', ...more })
const task = (tree, items, more = {}) => ({ state: 'active', blocked: null, closed: null, acceptance: { tree, items }, ...more })

test('queue guidance follows the CLI decision without dropping the original rows', async () => {
  const {queue, queueStep, canRunNext, selectableBlocks} = await import('./model.js')
  const actions = ['execute','review','plan','wait','observe','confirm','shared','blocked','unknown']
  const open = actions.map((queue_action,i)=>({id:'T-'+i, state:i%2?'paused':'queued',queue_action}))
  open[3].queue_until = '2030-03-04T01:02:00Z'
  open[6].queue_leader = 'T-0'
  const rows = queue({open,closed:[]},'tracking','','')
  assert.deepEqual(rows.map(r=>r.id),open.map(r=>r.id))
  const label = row => queueStep(row,(_zh,en)=>en,iso=>'local '+iso)
  assert.deepEqual(rows.map(label),['Can proceed','Review evidence','Planning only',
    'Wait until local 2030-03-04T01:02:00Z','Follow-up due','Needs confirmation',
    'Work shared with T-0','Blocked','Needs confirmation'])
  assert.equal(queueStep(rows[2],zh=>zh),'仅规划')
  assert.equal(queueStep(rows[6],zh=>zh),'与 T-0 共用执行')
  assert.deepEqual(rows.filter(canRunNext).map(r=>r.id),['T-0'])
  const blocked = rows.map(r=>({...r,kind:'blocked',previous_block:{need:'check'},block_revision:'v',next_action:'check'}))
  assert.deepEqual(selectableBlocks(blocked).map(r=>r.id),['T-0'])
  assert.equal(label({}), '')
  assert.equal(canRunNext({}),true)
})

test('only a pass on the tree it was reached on is a pass', () => {
  for (const [tree, expected] of [['same', 'pass'], ['recorded', 'pass'], ['changed', 'stale'], ['unknown', 'stale'], ['unchecked', 'stale'], ['later', 'stale']]) {
    assert.equal(verdict(item('pass'), tree), expected, tree)
  }
  for (const status of ['fail', 'waived', 'skip', 'unchecked']) assert.equal(verdict(item(status), 'same'), status)
  assert.equal(verdict(item('a status of a later version'), 'same'), 'unchecked')
})

test('nothing but a whole pass is called accepted or ready', () => {
  const pass = item('pass')
  assert.equal(standing(task('same', [pass])), 'ready')
  assert.equal(standing(task('recorded', [pass], { state: 'done', closed: 'x' })), 'accepted')
  assert.equal(standing(task('recorded', [pass, item('waived')], { state: 'done', closed: 'x' })), 'waived')
  assert.equal(standing(task('recorded', [], { state: 'done', closed: 'x' })), 'unknown')
  assert.equal(standing(task('recorded', [pass], { state: 'cancelled', closed: 'x' })), 'cancelled')
  assert.equal(standing(task('same', [pass, item('fail')])), 'open')
  assert.equal(standing(task('changed', [pass])), 'changed')
  assert.equal(standing(task('later', [pass])), 'unknown')
  assert.equal(standing(task('unchecked', [])), 'unchecked')
  assert.deepEqual(counts(task('same', [pass, item('fail'), item('skip')])), { passed: 1, total: 2 })
  assert.deepEqual(counts(task('changed', [pass])), { passed: 0, total: 1 })
})

test('a merged PR with a closed issue leaves tracking without claiming local acceptance', async () => {
  const { queue, selectableBlocks } = await import('./model.js')
  const integrated = task('recorded', [item('pass')], {
    id:'T-272', title:'Issue #272 (PR #508)', project_name:'harness', state:'integrated',
    closed:'2026-12-28T00:00:00Z', previous_block:{need:'old'}, block_revision:'old',
  })
  const data = { open:[], closed:[integrated], requests:[], asks:[] }
  assert.equal(standing(integrated), 'integrated')
  assert.equal(standing({...integrated, acceptance:{tree:'deferred',items:[]}}), 'integrated')
  assert.equal(waiting(data), 0)
  assert.deepEqual(queue(data,'tracking','','#272'), [])
  const rows = queue(data,'closed','harness','#272')
  assert.deepEqual(rows.map(row=>row.key), ['closed:T-272'])
  assert.deepEqual(selectableBlocks(rows), [])
  assert.match(WORDS.zh.standing.integrated(), /PR 已合并.*Issue 已关闭.*本地验收尚未确认/)
  assert.match(WORDS.en.standing.integrated(), /merged.*closed.*unconfirmed/)
})

test('open checks come first and elapsed time is readable', () => {
  const list = [item('pass', { source: 'generic' }), item('fail', { source: 'generic' }), item('pass'), item('fail')]
  assert.deepEqual(sorted(list).map(one => [one.source, one.status]), [['task', 'fail'], ['task', 'pass'], ['generic', 'fail'], ['generic', 'pass']])
  assert.deepEqual([span(5), span(130), span(-60), span(4320)], ['5m', '2h10m', '1h', '3d'])
})

test('the app answers only when the human allowed it, and a red line only by name', () => {
  const requests = [{ id: 'R-1', digest: 'a' }]
  assert.equal(mayAnswer({ requests, channels: ['desktop'] }, 'desktop'), true)
  assert.equal(mayAnswer({ requests, channels: ['codex'] }, 'desktop'), false)
  assert.equal(mayAnswer({ requests }, 'desktop'), false, 'a CLI from before channels were listed')
  assert.equal(mayAnswer({ requests: [{ id: 'R-1' }], channels: ['desktop'] }, 'desktop'), false)
  assert.equal(mayAnswer({ requests, channels: ['desktop'] }, 'phone'), false, 'each is allowed by its own name')
  assert.deepEqual([holds({ origin: 'secret' }), holds({ origin: 'declared' })], [true, false])
  const red = { level: 'red', target: 'Main' }
  assert.deepEqual([named(red, ''), named(red, 'dev'), named(red, ' main ')], [false, false, true])
  assert.equal(named({ level: 'scenario', target: 'x' }, ''), true)
})

test('both languages say everything', () => {
  const shape = value => (value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, shape(inner)])) : typeof value)
  assert.deepEqual(shape(WORDS.zh), shape(WORDS.en))
})

test('the example goes from stopped to accepted, and everything it names is in it', () => {
  const demo = JSON.parse(readFileSync(new URL('./demo.json', import.meta.url)))
  const [stopped, fixed, accepted] = demo.frames
  const find = frame => [...frame.board.open, ...frame.board.closed].find(one => one.id === demo.task)
  assert.equal(waiting(stopped.board), 1)
  assert.equal(standing(find(stopped)), 'open')
  assert.equal(waiting(fixed.board), 0)
  assert.equal(standing(find(fixed)), 'waived')
  assert.ok(find(accepted).closed)
  for (const frame of demo.frames) {
    assert.ok(WORDS.en.frames[frame.name])
    for (const one of [...frame.board.open, ...frame.board.closed]) {
      assert.ok(frame.handoff[one.id], one.id)
      for (const { evidence } of one.acceptance.items) if (evidence.startsWith('E-')) assert.ok(frame.evidence[evidence], evidence)
    }
  }
})

test('desktop search combines project, title and id without searching evidence', async () => {
  const { matching } = await import('./model.js')
  const rows = [{ id: 'T-12', title: 'Fix totals', root: '/work/Shop', evidence: 'private' }, { id: 'T-13', title: 'Fix map' }]
  assert.deepEqual(matching(rows, ' shop FIX 12 '), [rows[0]])
  assert.deepEqual(matching(rows, 'private'), [])
  assert.equal(matching(rows, ''), rows)
  assert.equal(standing(task('deferred', [])), 'unknown')
})

test('the desktop inbox keeps approvals separate from their tasks without repeating blocked work', async () => {
  const { queue } = await import('./model.js')
  const data = {
    requests: [{ id: 'R-1', task: 'T-1', what: 'Release' }],
    open: [
      { id: 'T-1', root: '/source/web', blocked: { need: 'A decision' } },
      { id: 'T-2', root: '/source/web', title: 'Details', deadline: '2030-12-31' },
      { id: 'T-3', root: '/source/server', deadline: '2029-12-31' },
    ],
    asks: [{ id: 'A-1', task: 'T-1', what: 'Check the interface' }],
    closed: [{ id: 'T-4', root: '/source/server' }],
  }
  const keys = (scope, project = '', query = '', sort = 'default') =>
    queue(data, scope, project, query, sort).map(row => row.key)
  assert.deepEqual(keys('all'), ['request:R-1', 'blocked:T-1', 'open:T-2', 'open:T-3', 'ask:A-1:T-1', 'closed:T-4'])
  assert.equal(keys('waiting').length, waiting(data))
  assert.deepEqual(keys('project', 'web', 'release'), ['request:R-1'])
  assert.deepEqual(keys('open', '', '', 'due'), ['open:T-3', 'open:T-2'])
  assert.deepEqual(keys('project', 'server'), ['open:T-3', 'closed:T-4'])
  assert.equal(data.open[0].kind, undefined)
})

test('one project across issue checkouts, including requests and questions', async () => {
  const {queue} = await import('./model.js')
  const open = [
    {id:'T-old', project_name:'harness', root:'/work/issue263'},
    {id:'T-harness-20260101-next', root:'/work/issue261'},
    {id:'T-other-20260101-next', root:'/other/issue261'},
  ]
  const data = {open, closed:[], requests:[{task:'T-old',id:'R-1'}], asks:[{task:open[1].id,id:'A-1'}]}
  assert.deepEqual(queue(data,'project','harness','').map(t=>t.id), ['R-1',open[0].id,open[1].id,'A-1'])
  assert.equal(queue(data,'project','harness','issue261').length,1)
})

test('batch unblock excludes requests, hidden tasks and changed records', async () => {
  const {queue, selectableBlocks} = await import('./model.js')
  const open = ['one','two'].map(id=>({id, state:'blocked', blocked:{}, block_revision:'v1'}))
  const data = {open,closed:[],asks:[],requests:[{task:'one',id:'R-1'}]}
  const picked = new Map(open.map(t=>[t.id,t.block_revision]))
  const eligible = query=>selectableBlocks(queue(data,'blocked','',query),picked).map(t=>t.id)
  assert.deepEqual(eligible(''),['one','two'])
  assert.deepEqual(eligible('two'),['two'])
  open[1].block_revision='v2'
  assert.deepEqual(eligible('two'),[])
  assert.deepEqual(eligible(''),['one'])
})

test('historical blockers stay in their actual task, not a second queue', async () => {
  const {queue} = await import('./model.js')
  const task = {id:'old', state:'queued', previous_block:{need:'reply'}, block_revision:'r1'}
  const data = {open:[task,{id:'live',blocked:{}}],closed:[],requests:[{id:'req'}],asks:[{who:'用户',task:'old',id:'decision'},{who:'provider',id:'external'}]}
  const ids=scope=>queue(data,scope,'','').map(r=>r.id)
  assert.deepEqual(ids('tracking'),['old','live'])
  assert.deepEqual(ids('blocked'),['live'])
  assert.deepEqual(ids('attention'),['req','decision'])
})

test('pull request checks ignore bare issues and ambiguous references', async () => {
  const {pullNumber} = await import('./model.js')
  assert.equal(pullNumber({title:'issue #123'}), null)
  assert.equal(pullNumber({title:'PR #11 or PR #12'}), null)
  assert.equal(pullNumber({title:'PR #11',previous_block:{need:'review PR #12'}}), 12)
})

test('only what harness allows is confirmed by hand', async () => {
  const { itemActions } = await import('./model.js')
  const item = (act, status = 'fail') => ({ id: 'D1', source: 'task', status, evidence: '', act })
  assert.equal(itemActions(item({ kind: 'manual', waive: true }), 'same').confirm.kind, 'manual')
  const command = itemActions(item({ kind: 'command', check: 'make test', waive: true }), 'same')
  assert.equal(command.confirm, null)
  assert.equal(command.check, 'make test')
  assert.ok(command.waive)
  assert.deepEqual(itemActions(item({ kind: 'manual' }, 'pass'), 'same'), {})
  assert.ok(itemActions(item({ kind: 'manual' }, 'pass'), 'changed').confirm)
  assert.equal(itemActions(item(undefined), 'same').confirm, null)
  assert.ok(itemActions({ id: 'handoff', source: 'generic', status: 'fail' }, 'same').handoff)
  assert.ok(itemActions({ id: 'approvals', source: 'generic', status: 'fail' }, 'same').approval)
})

test('a task closes only when every check holds on this tree', async () => {
  const { closable, openList, otherBranch, summaryFits } = await import('./model.js')
  const task = (tree, items, accept = { handoff: [] }) => ({ branch: 'main', acceptance: { tree, items, accept } })
  const pass = { id: 'D1', status: 'pass' }
  assert.ok(closable(task('same', [pass, { id: 'D2', status: 'waived' }])))
  assert.ok(!closable(task('changed', [pass])))
  assert.ok(!closable(task('same', [])))
  assert.ok(!closable(task('same', [pass, { id: 'D2', status: 'fail' }])))
  assert.ok(!closable(task('same', [{ id: 'D2', status: 'skip', detail: 'live check: always runs' }])))
  assert.ok(!closable(task('same', [pass], { handoff: ['stale'] })))
  assert.equal(openList(task('changed', [pass])).length, 1)
  assert.equal(otherBranch(task('same', [], { branch: 'dev' })), 'dev')
  assert.equal(otherBranch(task('same', [], { branch: 'main' })), '')
  assert.ok(summaryFits('连接器可以重新登录'))
  assert.ok(!summaryFits('  done   '))
})

test('read individual evidence IDs from human notes, with punctuation, paths and multiple runs',async()=>{
  const {evidenceIds}=await import('./model.js')
  assert.deepEqual(evidenceIds('E-20260102-abcdef：src/a.rs · E-20260102-abcdef（one）与 E-20260102-1020ab。'),
    ['E-20260102-abcdef','E-20260102-1020ab'])
  assert.deepEqual(evidenceIds('see E-20260102-abcdef1, E-../../bad'),[])
  assert.deepEqual(evidenceIds('E-1'),['E-1'])
})

test('same repository rule appears once with all paths, failures, skips and evidence intact',async()=>{
  const {repositoryChecks}=await import('./model.js')
  const check=(id,status)=>item(status,{source:'generic',id,evidence:'record '+id})
  const checks=[...Array.from({length:12},(_,i)=>check('untouched@code/'+i,'pass')),
    check('verify@','fail'), check('verify@client','skip'),check('verify@dir/a@b','pass'),check('rollback','fail')]
  const sections=repositoryChecks(checks)
  assert.equal(sections.length,3)
  assert.equal(sections.find(s=>s.rule==='untouched').rows.length,12)
  const group=sections.find(s=>s.rule==='verify')
  assert.equal(group.failed,1)
  assert.deepEqual(group.rows.map(r=>r.path),['','client','dir/a@b'])
  assert.equal(group.rows[1].item.status,'skip')
  assert.equal(group.rows[2].item.evidence,'record verify@dir/a@b')
  assert.equal(sections.find(s=>s.item)?.item.id,'rollback')
})

test('a historic run can succeed while the task still requires review',async()=>{
  const {runOutcome}=await import('./model.js')
  const ok={state:'verified'}
  assert.equal(runOutcome({exit_code:0},ok),'passed')
  assert.equal(runOutcome({exit_code:0},{state:'altered'}),'altered')
  assert.equal(runOutcome({exit_code:0,timed_out:true},ok),'timeout')
  assert.equal(runOutcome({exit_code:null},ok),'unknown')
  assert.equal(runOutcome({exit_code:1},ok),'failed')
  assert.equal(verdict(item('pass'),'changed'),'stale')
})
