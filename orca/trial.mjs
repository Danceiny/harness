import {sample,score} from './management-sample.mjs'
const {board,claims,merged}=sample()
let notify
window.orca={locale:'zh',host:{call:async name=>name==='storage.keys'?{keys:[]}:{workspaceId:'trial'}},
  plugin:{
    on(_,fn){notify=fn},
    async request(name,{command,args}){
      if(name==='harness.connect'){notify({token:'trial'});return {ok:true}}
      if(command==='board')return {ok:true,value:{board:structuredClone(board),problem:null}}
      if(command==='team'&&args.input.action==='snapshot')
        return {ok:true,value:{team:'demo',name:'演练',joined:true,transfers:[],progress:{items:[]}}}
      if(command==='team'&&args.input.action==='claim_list')return {ok:true,value:{claims}}
      if(command==='check_merge')return {ok:true,value:args.requestId===board.requests[0].id?merged:null}
      if(command==='choose_decision'){
        const row=board.business_decisions.find(d=>d.id===args.id&&d.revision===args.revision)
        if(row?.status==='pending'&&row.options.includes(args.choice)){
          Object.assign(row,{status:'accepted',receipt:'demo',choice:args.choice})
          return {ok:true,value:structuredClone(row)}
        }
      }
      return {ok:false,error:{kind:'failed',text:'练习环境不提供此操作'}}
    }
  }}
const modal=document.querySelector('#trial'),finish=document.querySelector('#finish')
modal.showModal()
document.querySelector('#start').onclick=async()=>{
  modal.close()
  const start=performance.now()
  await import('./app.js')
  finish.hidden=false
  finish.onclick=()=>{
    const answer=document.createElement('textarea'),send=document.createElement('button')
    answer.rows=5;answer.cols=36;answer.placeholder='每行填写一个完整问题'
    send.textContent='停止计时并评分'
    modal.replaceChildren(answer,send)
    modal.showModal()
    send.onclick=()=>{
      const record=score(answer.value,performance.now()-start)
      const result=document.createElement('pre')
      result.textContent=JSON.stringify(record,null,2)
      modal.replaceChildren(result)
      finish.remove()
    }
  }
}
