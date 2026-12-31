// Orca-only presentation. A business choice does not approve a command.
import { decisionDue, management, mergeTarget } from './attention.js'

export function managerDesk({el,button,tr,clock,board,state,panel,draw,say,wrong,words,
  refresh,requestCard,openTask,review,menu,capture,extras,progress,active}) {
  const invoke = (cmd,args) => panel.core.invoke(cmd,args)
  let checked, merges = new Map(), checking = false
  // Read only validated task references. Limit background gh queries across
  // all repaints and snapshot changes, rotating through unverified items.
  let refreshLater
  const recent = new Map()
  let cursor = ''
  function schedule(rows) {
    clearTimeout(refreshLater)
    if (checking || panel.expired || state.problem || !active()) return
    const cutoff = Date.now()-60000
    for (const [id,at] of recent) if (at <= cutoff) recent.delete(id)
    const candidates = rows.filter(row=>row.kind==='request' && row.digest && mergeTarget(row)?.number)
    if (!candidates.length) return
    const start = candidates.findIndex(row=>row.id===cursor)+1
    const next = [...candidates.slice(start),...candidates.slice(0,start)].find(row=>!recent.has(row.id))
    if (recent.size>=3 || !next) {
      const delay = Math.max(1000,Math.min(...recent.values())-cutoff)
      refreshLater = setTimeout(()=>{ if (active()) draw() },delay)
      return
    }
    const data = board()
    refreshLater = setTimeout(()=>{
      if (board()!==data || !active() || state.problem || checking) return
      cursor = next.id
      recent.set(next.id,Date.now())
      check(next)
    },200)
  }
  // A response belongs to exactly the snapshot displayed when the read began.
  // No authority or merge results are stored in browser preferences.
  async function check(request) {
    if (checking || state.problem || panel.expired) return
    const snapshot = board()
    checking = true
    draw()
    let result
    try {
      result = await invoke('check_merge',{requestId:request.id,digest:request.digest})
    } catch (error) { say(wrong(error), 'error') }
    checking = false
    if (snapshot === board() && !state.problem && !panel.expired) {
      if (checked !== snapshot) merges.clear()
      checked = snapshot
      merges.set(request.id,result)
      if (result?.state==='OPEN') state.movedAt = performance.now()
      setTimeout(()=>{
        if (checked === snapshot && merges.has(request.id) && merges.get(request.id) === result) {
          merges.delete(request.id)
          if (result?.state==='OPEN') state.movedAt = performance.now()
          if (active()) draw()
        }
      },60000)
    }
    draw()
  }

  async function submit(entry,choice) {
    if (state.deciding || panel.expired) return
    if (state.problem || !board().can_choose_business || !board().channels?.includes('desktop') || !board().business_decisions?.some(d=>d.id===entry.id &&
        d.status==='pending' && d.revision===entry.revision)) return say(words().stale)
    if (performance.now()-state.movedAt<700) return say(words().moved)
    state.deciding = entry.id
    draw()
    try {
      await invoke('choose_decision',{id:entry.id,revision:entry.revision,choice})
      say(tr('选择已记录。执行回执可在决策历史中查看。','Choice recorded. See decision history for execution receipts.'), 'success')
    } catch (error) {
      say(wrong(error)+' '+tr('请核对最新方案和历史回执。','Review the current options and receipt history.'), 'error')
    } finally {
      try { await refresh('write') }
      finally { state.deciding = ''; draw() }
    }
  }

  const fold = (key,title,content) => el('details',{'data-key':key},el('summary',{},title),content)
  const note = (...parts) => el('p',{class:'manager-note'},parts.filter(Boolean).join(' · '))
  function origin(d) {
    return fold('source-'+d.id,tr('来源与证据','Source and evidence'),[
      note(d.id,d.revision),d.status!=='pending' && el('p',{},d.evidence),
      [...board().open,...board().closed].some(t=>t.id===d.task)
        ? button('origin-'+d.id,d.task,()=>openTask(d.task)) : note(d.task),
    ])
  }
  const title = r => r.question || r.what || r.blocked?.need || r.title
  function card(row) {
    if (row.kind==='request') return el('div',{class:'manager-card'},
      row.pull && note(row.pull.repo,'PR #'+row.pull.number,'OPEN'),
      row.also?.length>0 && note(tr('合并同项申请','Same request'),...row.also),
      requestCard(row))
    const date = decisionDue(row)
    const business = row.kind==='business'
    const enabled = board().can_choose_business && board().channels?.includes('desktop')
    return el('article',{class:'manager-card'},
      note(row.project || row.project_name || row.associated?.project_name,
        Number.isFinite(Date.parse(date)) ? clock(date) : tr('截止时间未定','Due date unknown')),
      el('h3',{},title(row)),
      business ? [
        el('p',{},row.evidence),origin(row),
        !enabled && note(tr('请核对桌面通道及其负责人身份绑定。','Check the desktop channel and its owner identity.')),
        el('div',{class:'manager-choices'},row.options.map((choice,index)=>
          button('choose-'+row.id+'-'+index,index===0 ? [tr('建议 · ','Suggested · '),choice] : choice,()=>submit(row,choice),
            {disabled:!enabled || !!state.problem || !!state.deciding}))),
      ] : [
        row.blocked && note(row.blocked.reason,row.blocked.recommend),
        button('inspect-'+row.key,tr('查看并处理','Review'),()=>review(row)),
      ])
  }

  function unknown(row) {
    const t = row.associated
    const n = row.kind==='request' && mergeTarget(row)?.number
    const supported = n && row.digest
    return el('div',{class:'manager-line'},el('div',{},title(row),note(row.id,...(row.also||[])),
      supported && checked===board() && merges.has(row.id) && note(tr('未确认该申请仍有效','Still unverified'))),
      supported ? button('merge-'+row.id,tr('用本机 gh 核实','Check with local gh'),
        ()=>check(row),{disabled:checking || !!state.problem}) :
        row.claim ? button('claim-'+row.id,tr('查看认领','View claim'),()=>review(row)) :
        t && button('task-'+row.id,tr('查看任务','Task'),()=>openTask(t.id)))
  }

  function record(row) {
    const labels = {
      accepted:tr('已接收，尚未执行','Accepted, not executed'),
      claimed:tr('已领取，等待回执','Claimed, awaiting receipt'),
      succeeded:tr('执行成功','Succeeded'),failed:tr('执行失败','Failed')
    }
    return el('article',{},note(row.project,labels[row.status] || row.status),
      el('h3',{},row.question),el('p',{},row.choice),note(row.receipt,row.accepted_at && clock(row.accepted_at)),
      el('p',{},row.result),note(row.result_evidence),origin(row))
  }
  function page() {
    const data = board()
    const { decisions, unverified, history, risks, delivered } = management(data,{
      stale:!!state.problem, extra:extras(), merges:checked===data ? merges : undefined
    })
    schedule(unverified)
    const line = (t,risk) => el('div',{class:'manager-line'},el('div',{},t.title,
      note(t.project_name, risk ? t.escalation?.why || t.blocked?.reason || t.why : t.summary,
        risk && t.blocked?.recommend, risk && decisionDue(t) && clock(decisionDue(t)))),
      button((risk?'risk-':'delivery-')+t.id,tr('查看任务','Task'),()=>openTask(t.id)))
    return el('div',{class:'manager-home','data-row':'manager'},
      el('div',{class:'manager-wrap'},
        el('div',{class:'manager-toolbar'},menu(),el('h1',{},tr('需要我决定','My decisions'),
          el('span',{class:'manager-count'},state.problem?'—':String(decisions.length))),
          button('capture',tr('＋ 记一件事','＋ Capture'),capture(),{disabled:!!state.problem}),
          button('refresh',words().refresh,refresh,{disabled:!!state.deciding})),
        state.problem ? el('p',{role:'alert',class:'issue'},words().stale,' ',state.readAt && clock(state.readAt)) :
          decisions.length ? el('div',{class:'manager-grid'},decisions.map(card)) :
            note(tr('目前没有需要你决定的事项。','No decisions for you right now.')),
        el('h2',{},tr('交付风险','Delivery risks'),' · ',String(risks.length)),
        risks.map(t=>line(t,true)),
        unverified.some(row=>row.kind==='request' && mergeTarget(row)?.number) &&
          note(tr('可识别的合并请求会通过本机 gh 只读核实。','Identifiable merge requests are checked read-only with local gh.')),
        unverified.length>0 && fold('unverified',tr('待核实','Unverified')+' · '+unverified.length,unverified.map(unknown)),
        fold('delivery',tr('今日交付与进展','Delivered today and in progress'),[
          delivered.map(t=>line(t,false)),
          button('progress',tr('查看进展','View progress')+' · '+data.open.length,progress)]),
        fold('history',tr('决策历史','Decision history'),history.length ? history.map(record) :
          note(tr('暂无业务决策记录','No business decisions recorded')))))
  }
  return {page}
}
