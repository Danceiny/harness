import {test} from 'node:test'
import assert from 'node:assert/strict'
import {showSnapshot} from './snapshot.js'

const sample = {at:Math.floor(Date.now()/1000)-5,open:12,blocked:3,closed:8,title:'private'}
function fixture() {
  const rows=[]
  const shell={
    isConnected:true,
    ownerDocument:{createElement:tag=>({tag,setAttribute(key,value){this[key]=value}})},
    querySelector:()=>({before:row=>rows.push(row)})
  }
  return {rows,shell}
}
test('snapshot is a label on the placeholder, never actionable task data',async()=>{
  const {rows,shell}=fixture()
  const commands=[]
  assert.equal(await showSnapshot(async name=>{commands.push(name);return sample},shell,'en'),true)
  assert.deepEqual(commands,['startup_snapshot'])
  assert.equal(rows.length,1)
  assert.equal(rows[0].tag,'p')
  assert.equal(rows[0].role,'status')
  assert.match(rows[0].textContent,/read only.*12 open.*3 blocked.*8 closed/)
  assert.doesNotMatch(rows[0].textContent,/private/)
})
test('missing, expired, malformed or mismatched summaries never affect startup',async()=>{
  const {shell,rows}=fixture()
  for (const summary of [null,{}, {...sample,open:-1},{...sample,blocked:13},
    {...sample,at:sample.at-86400},{...sample,at:sample.at+3600},{...sample,closed:'not a number'}]) {
    assert.equal(await showSnapshot(async()=>summary,shell,'zh'),false)
  }
  assert.equal(await showSnapshot(async()=>{throw Error('old host')},shell,'zh'),false)
  assert.deepEqual(rows,[])
})
test('a late summary cannot replace a fresh board or error page',async()=>{
  const {rows,shell}=fixture()
  let complete
  const result=showSnapshot(()=>new Promise(resolve=>{complete=resolve}),shell,'zh')
  shell.isConnected=false
  complete(sample)
  assert.equal(await result,false)
  assert.deepEqual(rows,[])
})
