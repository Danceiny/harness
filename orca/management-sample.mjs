// Fixed, synthetic timed exercise. No CLI, host, network or real workspaces.
export function sample(now = Date.now()) {
  const at = minutes => new Date(now + minutes * 60000).toISOString()
  const projects = ['酒店','航班','搜索','支付','客服','账单','库存','会员']
  const titles = ['上线窗口不足','明日排期','PR #41','PR #42','核对待领取工作','核对负责人','库存回读延迟','会员同步延迟']
  const open = Array.from({length:37},(_,i)=>({
    id:'T-sample-'+i, title:titles[i] || '例行核对 '+i, goal:'对照来源检查交付结果',
    project_name:projects[i%8], root:'/sample/'+i, state:'active', priority:'P1',
    created:at(-60), updated:at(-2), deadline:at(60+i), closed:null,
    harm:[0,6,7].includes(i)?'now':'possible', block_revision:'snapshot-'+i,
    branch:'main', in_hand:i===5, summary:'', blocked:null, acceptance:{tree:"same",items:[]}
  }))
  const requests = [2,3].map(i=>({
    id:'R-sample-'+i, task:open[i].id, project_name:open[i].project_name, digest:'digest-'+i,
    state:'pending', what:'合并 PR #'+(39+i), command:'gh pr merge '+(39+i),
    merge_target:{repo:'sample/search',number:39+i},scenario:'shared-change', created:at(-15), facts:[], level:'red',
    also:i===3?['R-duplicate']:[], target:'sample'
  }))
  const business_decisions = [
    ['今晚的上线是否延期？',['推迟到明早','取消本次上线'],'验证还需 40 分钟，距承诺时间仅剩 30 分钟。'],
    ['明天先做哪一项？',['票价校验','舱位筛选'],'排期只有一个开发名额。']
  ].map(([question,options,evidence],i)=>({
    id:'B-'+String(i+1).repeat(32),revision:'a'.repeat(32),task:open[i].id,
    project:open[i].project_name,question,options,evidence,due:at(15+45*i),status:'pending'
  }))
  const board = {schema:'harness.board/v1',at:at(0),engineer:{id:'sample',name:'演练'},
    channels:['desktop'],can_choose_business:true,open,closed:[],requests,asks:[],business_decisions}
  const claims = [4,5].map(i=>({id:'sample-'+i,task:open[i].id,author:'演练',
    project:open[i].project_name,title:open[i].title,status:i===4?'expired':'claimed',
    owner:i===4?'':'协作者',commitment:at(i===4?-15:120)}))
  const merged = {repo:'sample/search',number:41,state:'MERGED'}
  return {board,claims,merged}
}

// Independently labelled before the trial, never taken from the rendered cards.
export function score(text,elapsedMs) {
  const expected=['今晚的上线是否延期？','明天先做哪一项？']
  const items=text.split('\n').map(x=>x.trim()).filter(Boolean)
  const missed=expected.filter(q=>!items.includes(q))
  const extra=items.filter((q,i)=>!expected.includes(q)||items.indexOf(q)!==i)
  const seconds=Math.ceil(elapsedMs)/1000
  return {sample:'orca-701-v1',seconds,items,missed,extra,
    passed:seconds>=0&&seconds<=300&&!missed.length&&!extra.length}
}
