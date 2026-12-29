import { attentionMemory, initiative, pathOf, due, concern, conclusion, focusRows } from './attention.js'

// An explicit drill-down is a question. Rendering, scrolling, refresh and
// automatic selection must never train the view or acknowledge decisions.
export function reviewDesk({el,button,tr,board,draw,select,openTask,inspect,clock}) {
  let engineer,history,question
  function memory() {
    const current=JSON.stringify([board()?.engineer.id,board()?.engineer.home])
    if (current!==engineer) {
      engineer=current
      history=attentionMemory(localStorage,board()?.engineer)
      question=null
    }
    return history
  }
  const topics=()=>({
    outcome:tr('影响什么？','What changes?'),risk:tr('卡在哪里？','What blocks it?'),
    delivery:tr('谁在何时交付？','Who delivers when?'),evidence:tr('依据是什么？','What supports this?')
  })
  function explain(row,topic,doc) {
    const claim=row.claim || row.related?.[0]?.claim
    const owner=claim ? claim.owner : row.progress?.engineer?.name || (row.associated && board()?.engineer.name)
    const when=claim?.commitment || due(row)
    if (topic==='delivery') return [owner || tr('待认领','Unclaimed'),' · ',when ? clock(when) : tr('尚未承诺时间','No delivery promised'),
      row.attention?.next && ' · '+row.attention.next]
    if (topic==='risk') return concern(row) || row.blocked?.reason || (claim && !claim.owner ?
      tr('等待认领，复查时间 ','Unclaimed. Review at ')+clock(new Date(1000*claim.deadline)) :
      tr('尚无已记录的阻碍','No blocker recorded'))
    if (topic==='outcome') return row.goal || row.progress?.goal || row.attention?.conclusion || claim?.result || row.summary || row.title
    if (row.progress?.evidence?.length) return row.progress.evidence.slice(0,3).join(' · ')
    const proof=(doc?.acceptance?.items || []).filter(i=>i.evidence)
    if (proof.length) return [doc.acceptance.tree==='same'?tr('当前版本','Current revision'):tr('历史依据，需复核','Recorded, recheck revision'),
      ' · ',proof.slice(0,3).map(i=>i.evidence).join(' · ')]
    return doc?.compact?.references || claim?.result || row.progress?.source?.generated_at ||
      (row.claim?tr('等待结果','Awaiting result'):tr('打开验收清单核对','Inspect checks'))
  }
  function questions(row,doc) {
    const group=row.kind==='initiative'
    const peers=group?row.items:[row]
    const hints=memory()
    const preferred=group?row.topic:hints.prefer(row,peers)
    const active=question?.key===row.key ? question.topic : preferred
    const labels=topics()
    const choose=topic=>{
      if (active!==topic) hints.ask(row,topic)
      question={key:row.key,topic:active===topic?'':topic}
      draw()
    }
    return el('div',{class:'followups'},el('div',{class:'team-line'},
      Object.keys(labels).sort((a,b)=>Number(b===preferred)-Number(a===preferred)).map(t=>
        button('why-'+t,labels[t],()=>choose(t),{'aria-pressed':String(active===t)}))),
      active && el('div',{class:'answers'},(group?focusRows(row,active):peers).slice(0,5).map(r=>
        el('p',{},group && el('strong',{},active==='outcome' ? pathOf(r)[pathOf(row).length] || r.title : r.title,'　'),
          group && r.associated && active==='evidence' ?
            button('proof-'+r.key,tr('核对依据','Inspect'),()=>openTask(r.id)) : explain(r,active,doc)))))
  }
  function overview(group) {
    const hints=memory()
    const branch=group.project_name
    const lead=group.lead
    const attention=group.risk.length
    const link=r=>button('inspect-'+r.key,[
      el('span',{},el('strong',{},r.title),el('small',{},[
        pathOf(r).slice(pathOf(group).length).join(' / '),
        r.claim?.owner && '@'+r.claim.owner, concern(r) || r.attention?.next || r.attention?.conclusion,
        due(r) && clock(due(r))].filter(Boolean).join(' · '))),
      el('span',{class:concern(r)?'bad':'dim'},concern(r)?tr('有阻碍','Blocked'):
        hints.change(r)==='changed'?tr('有变化','Changed'):tr('查看','View'))
    ],()=>{
      hints.read(r)
      if (r.kind==='shared') inspect(r)
      else openTask(r.id)
    },{class:'outcome-link'})
    const important=group.items.filter(r=>concern(r) || hints.change(r)!=='same')
    const rest=group.items.filter(r=>!important.includes(r))
    const next=group.items.some(r=>pathOf(r).length>pathOf(group).length)
    return [
      el('p',{class:'lead-conclusion'},pathOf(lead)[pathOf(group).length] && pathOf(lead)[pathOf(group).length]+' · ',conclusion(lead)),
      el('p',{class:'dim'},attention?tr(`${attention} 项有阻碍`,`${attention} blocked`):
        tr('暂无已记录的阻碍','No blocker recorded'),' · ',group.deadline ?
        tr('最近承诺 ','Next commitment ')+clock(group.deadline) : tr('未约定交付时间','No delivery promised')),
      questions(group),
      el('div',{class:'team-line'},button('enter-initiative',next?tr('查看子项目','Explore subprojects'):tr('查看交付事项','Explore outcomes'),()=>select('project',branch),{class:'primary'}),
        button('capture-here',tr('记在此项目','Capture here'),()=>inspect(null,branch))),
      el('h2',{},tr('需要关注','Needs attention')),
      important.length ? important.slice(0,5).map(link) : el('p',{class:'dim'},tr('已看过的承诺没有变化。','Reviewed commitments are unchanged.')),
      important.length>5 && el('details',{'data-key':'more-outcomes'},el('summary',{},tr('其余事项','More'),' · ',important.length-5),important.slice(5).map(link)),
      rest.length>0 && el('details',{'data-key':'unchanged'},el('summary',{},tr('已看过，承诺未变','Reviewed, unchanged'),' · ',rest.length),rest.map(link))]
  }
  function lead(row) {
    const when=due(row)
    const project=initiative(row)
    return [
      (project || when) && el('div',{class:'team-line'},
        project && button('back-project',project,()=>select('project',project)),
        when && el('span',{class:'dim'},tr('承诺交付 ','Delivery '),clock(when))),
      row.escalation?.why && el('p',{class:'bad'},row.escalation.why),
      row.attention?.conclusion && el('p',{class:'lead-conclusion'},row.attention.conclusion)
    ]
  }
  return {memory,questions,overview,lead,reset:()=>{question=null}}
}
