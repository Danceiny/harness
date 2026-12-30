import test from 'node:test'
import assert from 'node:assert/strict'
import {management} from '../apps/workbench/attention.js'
import {sample,score} from './management-sample.mjs'

test('timed sample has exactly two decisions across eight projects after reconciliation',()=>{
  const {board,merged,claims}=sample()
  assert.equal(board.open.length,37)
  assert.equal(new Set(board.open.map(t=>t.project_name)).size,8)
  const state={merges:new Map([['R-sample-2',merged]]),extra:claims.map(claim=>({
    kind:'shared',initiated:true,actionable:claim.status==='expired',claim,
    id:claim.id,task:claim.task,key:'claim:'+claim.id
  }))}
  const {decisions,risks,unverified}=management(board,state)
  assert.deepEqual(decisions.map(d=>d.question),['今晚的上线是否延期？','明天先做哪一项？'])
  assert.equal(risks.length,3)
  assert.deepEqual(unverified.map(t=>t.id).sort(),['R-sample-3','sample-4'])
  assert.equal(management(board,{...state,stale:true}).decisions.length,0)
})

test('the independent clock and fixed list reject omissions, duplicates and late answers',()=>{
  const first='今晚的上线是否延期？',second='明天先做哪一项？'
  const both=second+'\n'+first
  assert.equal(score(both,300000).passed,true)
  assert.equal(score(both,300001).passed,false)
  assert.deepEqual(score(first,200).missed,[second])
  assert.deepEqual(score(both+'\n'+first,200).extra,[first])
  assert.deepEqual(score(both+'\n合并 PR #42',200).extra,['合并 PR #42'])
})
