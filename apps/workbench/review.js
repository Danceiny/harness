import { attentionMemory, initiative, pathOf, due, commitment, concern, conclusion, focusRows } from './attention.js'
import { queueStep, canRunNext } from './model.js'

// An explicit drill-down is a question. Rendering, scrolling, refresh and
// automatic selection must never train the view or acknowledge decisions.
export function reviewDesk({el,button,tr,board,draw,select,openTask,inspect,clock,storage,showChecks}) {
  let engineer,history,question
  function memory() {
    const current=JSON.stringify([board()?.engineer.id,board()?.engineer.home])
    if (current!==engineer) {
      engineer=current
      history=attentionMemory(storage,board()?.engineer)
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
    const owner=claim ? claim.owner : row.progress?.engineer?.name || (typeof row.owner==='string' && row.owner)
    const when=commitment(row)
    if (topic==='delivery') return [owner || (claim?.status==='open'?tr('待认领','Unclaimed'):tr('未记录负责人','Owner not recorded')),' · ',when ? clock(when) : tr('尚未承诺时间','No delivery promised'),
      canRunNext(row) ? row.attention?.next && ' · '+row.attention.next : ' · '+queueStep(row,tr,clock)]
    if (topic==='risk') return concern(row) || row.blocked?.reason || (claim && !claim.owner ?
      tr('等待认领，复查时间 ','Unclaimed. Review at ')+clock(new Date(1000*claim.deadline)) :
      tr('尚无已记录的阻碍','No blocker recorded'))
    if (topic==='outcome') return row.goal || row.progress?.goal || row.attention?.conclusion || claim?.result || row.summary || row.title
    if (row.progress?.evidence?.length) return row.progress.evidence.slice(0,3).join(' · ')
    const proof=(doc?.acceptance?.items || []).filter(i=>i.evidence)
    if (proof.length) {
      const past=doc.acceptance.tree!=='same' && doc.acceptance.tree!=='recorded'
      return [past ? tr('旧记录仅供参考。请核对当前版本。','Earlier records only. Check this version.') :
        tr('按验收项查看说明和运行结果。','See the notes and runs for each check.'),
        button('view-checks',tr('查看验收项','See checks'),showChecks)]
    }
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
    const child=pathOf(lead)[pathOf(group).length]
    const next=group.items.some(r=>pathOf(r).length>pathOf(group).length)
    const action=canRunNext(lead) ? lead.attention?.next || lead.blocked?.recommend || lead.progress?.next : queueStep(lead,tr,clock)
    const statement=conclusion(lead)
    const date=commitment(lead)
    const others=group.items.filter(r=>r!==lead)
    const important=others.filter(r=>concern(r) || hints.change(r)!=='same')
    const rest=others.filter(r=>!important.includes(r))
    const link=r=>button('inspect-'+r.key,[
      el('span',{},el('strong',{},r.title),el('small',{},[
        pathOf(r).slice(pathOf(group).length).join(' / '),
        r.claim?.owner && '@'+r.claim.owner, concern(r) || (canRunNext(r) ? r.attention?.next || r.attention?.conclusion : queueStep(r,tr,clock)),
        due(r) && clock(due(r))].filter(Boolean).join(' · '))),
      el('span',{class:'dim'},'›')
    ],()=>{
      hints.read(r)
      if (r.kind==='shared') inspect(r)
      else openTask(r.id)
    },{class:'outcome-link'})
    const moreRisks=important.filter(concern).length
    return [
      el('p',{class:'lead-conclusion'},child && child+' · ',statement),
      (action && action!==statement || date) && el('p',{class:'next-commitment'},
        action && action!==statement && [el('strong',{},tr('下一步','Next')),action],
        date && [action && action!==statement && ' · ',tr('承诺交付 ','Due '),clock(date)]),
      el('div',{class:'team-line'},button('enter-initiative',next?tr('查看子项目','Explore subprojects'):tr('查看交付事项','Explore outcomes'),()=>select('project',branch),{class:'primary'}),
        button('capture-here',tr('记在此项目','Capture here'),()=>inspect(null,branch))),
      el('details',{'data-key':'project-questions',class:'dig-deeper',open:!!group.topic || question?.key===group.key},
        el('summary',{},tr('追问','Explore')),questions(group)),
      important.length>0 && el('details',{'data-key':'more-outcomes',class:'dig-deeper'},
        el('summary',{},tr('其他事项','Other outcomes'),moreRisks ? tr(' · '+moreRisks+' 项受阻',' · '+moreRisks+' blocked') : ' · '+important.length),important.map(link)),
      rest.length>0 && el('details',{'data-key':'unchanged',class:'dig-deeper'},
        el('summary',{},tr('已看过，承诺未变','Reviewed, unchanged'),' · ',rest.length),rest.map(link))]
  }
  function lead(row,lastNote) {
    const when=commitment(row)
    const project=initiative(row)
    return [
      (project || when) && el('div',{class:'team-line'},
        project && button('back-project',project,()=>select('project',project)),
        when && el('span',{class:'dim'},tr('承诺交付 ','Delivery '),clock(when))),
      row.escalation?.why && el('p',{class:'bad'},row.escalation.why),
      row.attention?.conclusion && lastNote?.split(' ').slice(1).join(' ')!==row.attention.conclusion && el('p',{class:'lead-conclusion'},row.attention.conclusion)
    ]
  }
  return {memory,questions,overview,lead,reset:()=>{question=null}}
}
