// A batch owns its original project selection. A later filter only changes the
// view. Text from tasks, tools and models is rendered as text nodes throughout.
const usd = n => Number.isFinite(n) ? '$'+n.toLocaleString(undefined,{maximumFractionDigits:6}) : '—'
const ratio = (before,after) => before>0 && Number.isFinite(after) ? ((1-after/before)*100).toFixed(1)+'%' : '—'
const sum = (rows,name) => rows.reduce((total,row)=>total+(Number.isFinite(row[name])?row[name]:0),0)
const day = date => new Date(+date-date.getTimezoneOffset()*60000).toISOString().slice(0,10)
const terminal = ['completed','cancelled','stopped']

export function jobViews({el,button,tr,draw,line,note,time,join,count,list,openTask,command,cancel}) {
  let first, draft, selected, period, from, to, historyPage, filterState
  function reset() {
    first=true; draft=null; selected=''; period=7; from=to=''; historyPage=0; filterState=''
  }
  reset()
  function update(fn) { cancel(); fn(); draw() }
  const tabs = ()=>[
    ['batches',tr('批次与进度','Batches')],['trends',tr('趋势与收益','Trends and returns')],
    ['quality',tr('质量复验','Quality')],['policy',tr('调度与预算','Schedule and budget')]]
  const label = project => project==='*' ? tr('全部已授权项目','All authorized projects') : project
  const states = ()=>({
    queued:tr('排队中','Queued'),running:tr('执行中','Running'),pausing:tr('暂停中','Pausing'),
    cancelling:tr('取消中','Cancelling'),paused:tr('已暂停','Paused'),waiting:tr('等待中','Waiting'),
    cancelled:tr('已取消','Cancelled'),stopped:tr('已强停','Stopped'),completed:tr('已结束','Completed'),
    pending:tr('待处理','Pending'),done:tr('完成','Done'),skipped:tr('跳过','Skipped'),failed:tr('失败','Failed'),
    unknown:tr('待核对','Unconfirmed'),pass:tr('通过','Passed'),suspect:tr('待复验','Suspect'),
    inconclusive:tr('证据不足','Inconclusive'),idle:tr('空闲自动','When idle'),
    scheduled:tr('定时','Scheduled'),manual:tr('手动','Manual'),shown:tr('已展示','Shown'),
    recall:tr('召回','Recalled'),cited:tr('已引用','Cited')})
  const state = key => Object.hasOwn(states(),key) ? states()[key] : key
  const metric = (title,value,detail) => el('div',{class:'metric'},el('div',{},title),el('strong',{},value),note(detail))
  const picker = (key,title,values,value,change) => el('label',{},title,
    el('select',{'data-key':'govern-'+key,onchange:e=>update(()=>change(e.target.value))},
      values.map(([v,n])=>el('option',{value:v,selected:v===value},n))))
  const scope = (project,row)=>!project || project==='*' || row.project===project
  const applicable = (jobs,project)=>Object.hasOwn(jobs.policies || {},project)
    ? jobs.policies[project] : jobs.policies?.['*']
  function start(project,jobs) {
    return command('govern-start',join(tr('整理下一批','Run next batch'),label(project)),
      join(label(project),tr('按当前授权和预算提交一批整理？','Submit this batch under the current authorization and limits?')),
      ()=>({command:'start',project,request_id:crypto.randomUUID()}),!project || (project!=='*' && !list(jobs.projects).includes(project)))
  }
  function receipt(result,request) {
    if (request.command==='policy') return tr('调度设置已保存。','Schedule saved.')
    if (['start','validate'].includes(request.command) && result?.id) { selected=result.id; historyPage=0; filterState='' }
    return join(result?.id || request.id,tr('操作已提交','Request submitted'),result?.reason || result?.error)
  }

  function policy({project,report}) {
    const jobs = report.jobs
    const key = project || '*'
    const global = key==='*'
    const saved = applicable(jobs,key)
    const own = Object.hasOwn(jobs.policies || {},key)
    const value = draft || {enabled:saved?.enabled ?? false,mode:saved?.mode || 'idle',
      interval_minutes:saved?.interval_minutes ?? 60,daily_tokens:saved?.daily_tokens ?? 262144,
      validation_tokens:saved?.validation_tokens ?? 65536}
    const set = (k,v)=>{ draft={...value,[k]:v} }
    const number = (k,title) => el('label',{},title,el('input',{'data-key':'govern-'+k,type:'number',min:k==='interval_minutes'?1:0,
      step:1,value:value[k],oninput:e=>{cancel();draft={...(draft || value),[k]:e.target.value}},onchange:()=>draw()}))
    const next = {...value}
    const invalid = ['daily_tokens','validation_tokens','interval_minutes'].some(k=>{
      next[k] = Number(value[k])
      return value[k]==='' || !Number.isSafeInteger(next[k]) || next[k]<(k==='interval_minutes'?1:0)
    })
    const name = global ? tr('全局默认','Global defaults') : project
    const invalidLimit = next.interval_minutes>10080 || next.daily_tokens>1e9 || next.validation_tokens>next.daily_tokens
    const permission = tr('允许将脱敏的任务字段发送给配置的整理模型，按所选模式处理并隔离验证。用量计入预算。',
      'Allow sending redacted task fields to the configured model for processing in this mode and isolated validation. Usage counts toward the budget.')
    return el('article',{},line(el('h2',{},name),!global && note(own?tr('独立设置','Project override'):tr('继承全局','Inherited'))),
      note(join(jobs.provider,permission)),
      el('div',{class:'govern-fields'},
        picker('enabled',tr('模型授权','Model access'),[['no',tr('禁止','Off')],['yes',tr('允许','Allow')]],value.enabled?'yes':'no',v=>set('enabled',v==='yes')),
        picker('mode',tr('运行方式','Mode'),['manual','idle','scheduled'].map(k=>[k,state(k)]),value.mode,v=>set('mode',v)),
        value.mode==='scheduled' && number('interval_minutes',tr('间隔（分钟）','Interval (minutes)')),
        number('daily_tokens',tr('每日总额度（Token）','Daily token limit')),
        number('validation_tokens',tr('其中验证额度（Token）','Validation token sublimit'))),
      note(tr('用户任务优先。每次处理预留 32,768 Token，对照验证预留 65,536 Token，实际用量可能不同。项目不能超出全局额度。',
        'User work goes first. Reserve 32,768 tokens per item and 65,536 per comparison. Actual usage may vary. Global limits also apply.')),
      invalid && el('p',{role:'alert'},tr('请填写整数额度和正数间隔。','Use whole numbers and a positive interval.')),
      invalidLimit && el('p',{role:'alert'},tr('间隔上限 10080 分钟，总额度上限 10 亿，验证额度不能超过总额度。','Maximum interval 10080 minutes, daily limit 1 billion. Validation must fit the daily limit.')),
      !global && !jobs.policies?.['*']?.enabled && note(tr('全局模型授权未开启。请切到全部已授权项目设置全局默认值。','Global access is off. Switch to all authorized projects to set global defaults.')),
      line(command('govern-save',tr('保存设置','Save settings'),
        join(name,next.enabled?join(jobs.provider,permission,state(next.mode),count(next.daily_tokens)+' / '+count(next.validation_tokens)):tr('禁止调用模型？','Disable model access?')),
        ()=>({command:'policy',project:key,policy:next}),invalid || invalidLimit),
        !global && own && command('govern-inherit',tr('恢复继承','Use global defaults'),join(name,tr('删除项目覆盖设置并继承全局授权及预算？','Remove this override and inherit global access and limits?')),
          ()=>({command:'policy',project:key,policy:null}))))
  }

  function controls(row,items) {
    const choices = {
      pause:[tr('暂停本批','Pause batch'),tr('完成当前条目后暂停？','Pause after the current item?')],
      resume:[tr('继续','Resume'),tr('继续执行未完成的条目？','Continue unfinished items?')],
      cancel:[tr('取消本批','Cancel batch'),tr('完成当前条目后结束本批并保留成果？','End this batch after the current item and keep results?')],
      stop:[tr('强制停止','Force stop'),tr('立即中断？未确认的调用可能已计费。','Interrupt now? Unconfirmed calls may already have been billed.')],
      retry:[tr('仅重试失败项','Retry failures'),tr('仅重试失败的条目并计入预算？','Retry failures only and charge usage to the budget?')]}
    const keys = terminal.includes(row.state) ? (items.some(i=>i.state==='failed')?['retry']:[]) :
      row.state==='waiting'?['resume','pause','cancel']:row.state==='paused'?['resume','cancel']:['pausing','cancelling'].includes(row.state)?['stop']:['pause','cancel','stop']
    return line(keys.map(k=>command('govern-'+k+'-'+row.id,choices[k][0],join(row.id,label(row.project),choices[k][1]),
      ()=>({command:k,id:row.id,revision:row.revision}),!Number.isSafeInteger(row.revision))))
  }
  function original(source) {
    const quote = text => el('div',{class:'govern-quote'},text)
    let row
    try { row=JSON.parse(source) } catch { return quote(source) }
    if (!row || typeof row!=='object') return quote(source)
    const group = (title,entries)=>entries.length>0 && el('div',{},el('strong',{},title),entries.map(quote))
    const texts = entries=>list(entries).map(r=>r?.text).filter(t=>typeof t==='string' && t)
    return [
      group(tr('原始目标','Original goal'),[row.title,row.goal].filter(t=>typeof t==='string' && t)),
      group(tr('原始约束','Original constraints'),texts(row.constraints)),
      group(tr('验收条件','Acceptance criteria'),texts(row.dod)),
      el('details',{},el('summary',{},tr('完整脱敏输入','Full redacted input')),quote(JSON.stringify(row,null,2)))]
  }
  const callsFor = item => list(item.attempts).length ? item.attempts : item.usage ? [item.usage] : []
  function batches({report,project,known,move}) {
    const jobs = report.jobs
    const all = list(jobs.batches).filter(b=>scope(project,b) || (b.project==='*' && list(b.items).some(i=>i.project===project)))
      .sort((a,b)=>Date.parse(b.at)-Date.parse(a.at))
    const filtered = all.filter(b=>!filterState || b.state===filterState)
    const row = filtered.find(b=>b.id===selected) || filtered[0]
    const items = list(row?.items)
    const usage = items.flatMap(callsFor)
    const tokens = usage.every(u=>Number.isSafeInteger(u.tokens)) ? count(sum(usage,'tokens')) : '—'
    const total = k=>items.filter(i=>i.state===k).length
    const finished = items.filter(i=>!['pending','running'].includes(i.state)).length
    const ops = new Map(report.operations.map(op=>[op.id,op]))
    const results = items.flatMap(i=>list(i.operations).map(id=>ops.get(id))).filter(Boolean)
    const pairs = items.filter(i=>i.before>0 && Number.isFinite(i.after) && list(i.operations).some(id=>ops.get(id)?.kind==='compact'))
    const before=sum(pairs,'before'), after=sum(pairs,'after')
    const config = jobs.policies?.['*']?.enabled && applicable(jobs,project || '*')
    const size = 12
    if (historyPage*size>=filtered.length) historyPage=0
    return [
      line(note(join(config?.enabled?state(config.mode):tr('尚未授权模型','Model access off'),jobs.provider,
          tr('全局待核对 ','Global backlog ')+count(report.stats?.pending))),
        button('govern-configure',tr('调度设置','Configure'),()=>move('policy',project))),
      !project && note(tr('先选择项目。跨项目整理需显式选择全部已授权项目。','Choose a project. Select all authorized projects explicitly for a cross-project batch.')),
      row ? el('article',{class:'govern-batch'},
        line(el('h2',{},join(label(row.project),row.id)),el('strong',{role:'status'},state(row.state))),
        note(join(time(row.at),state(row.trigger),Number.isFinite(row.elapsed_ms) && (row.elapsed_ms===0 ? '< 1 s' : count(row.elapsed_ms)+' ms'),
          usage.length>0 && join(tr('调用 ','Calls ')+count(usage.length),tokens+' Token'),row.reason)),
        el('progress',{'aria-label':tr('批次进度','Batch progress'),value:finished,max:items.length || 1}),
        line(el('strong',{},finished+' / '+items.length),join(tr('扫描 ','Scanned ')+count(row.checked),tr('未处理 ','Remaining ')+count(items.length-finished))),
        controls(row,items),
        el('div',{class:'metrics'},
          metric(tr('完成','Done'),count(total('done')),join(tr('跳过 ','Skipped ')+total('skipped'),tr('失败 ','Failed ')+total('failed'),tr('待核对 ','Unconfirmed ')+total('unknown'))),
          metric(tr('压缩','Compact'),count(results.filter(o=>o.kind==='compact').length),pairs.length?count(before)+' → '+count(after)+tr(' 字符',' chars'):'—'),
          metric(tr('压缩率','Reduction'),ratio(before,after),tr('按配对字符数','By paired characters')),
          metric(tr('新增知识','Distilled'),count(results.filter(o=>o.kind==='learn').length),tr('按知识条数','Knowledge entries'))),
        !items.length && note(tr('本批没有处理条目。','No items in this batch.')),
        items.map((item,i)=>{
          const attempts = callsFor(item)
          return el('details',{'data-key':'item-'+row.id+'-'+i},
            el('summary',{},join(state(item.state),item.project,item.task,item.reason)),
            known.has(item.task) && button('govern-open-'+i,tr('打开原任务','Open original task'),()=>openTask(item.task)),
            item.version && note(tr('来源版本 ','Source version '),item.version),
            item.verdict?.status && note(join(state(item.verdict.status),item.verdict.reason)),
            item.source && original(item.source),
            list(item.operations).map(id=>{
              const op=ops.get(id)
              return [note(join(id,state(op?.kind),op?.reason)),
                op?.active && !op.stale && op.text && el('div',{class:'govern-quote'},op.text)]
            }),
            attempts.map(usage=>note(join(usage.call_id,usage.model || usage.provider,tr('输入 ','Input ')+count(usage.input_tokens),tr('缓存 ','Cached ')+count(usage.cached_tokens),
              tr('输出 ','Output ')+count(usage.output_tokens),usd(usage.cost_usd)))))}))
        : note(tr('当前范围没有批次。','No batches in this view.')),
      line(el('h2',{},tr('批次记录','Batch history')),
        picker('state',tr('状态 ','Status '),[['',tr('全部','All')],...[...new Set(all.map(b=>b.state).concat(filterState || []))].map(k=>[k,state(k)])],filterState,v=>{filterState=v;historyPage=0})),
      filtered.slice(historyPage*size,(historyPage+1)*size).map(b=>button('batch-'+b.id,join(time(b.at),label(b.project),b.id,state(b.state)),
        ()=>update(()=>{selected=b.id}),{class:'govern-history','aria-pressed':String(b===row)})),
      filtered.length>size && line(button('govern-older',tr('上一页','Previous'),()=>update(()=>historyPage--),{disabled:!historyPage}),
        button('govern-newer',tr('下一页','Next'),()=>update(()=>historyPage++),{disabled:(historyPage+1)*size>=filtered.length}))]
  }

  function trends({report,project}) {
    const metrics = report.jobs.metrics
    const start = new Date()
    start.setDate(start.getDate()-period+1)
    const since = period ? day(start) : from, until = period ? day(new Date()) : to
    const includes = d => d && d>=since && d<=until
    const rows = list(metrics?.days).filter(row=>scope(project,row) && includes(row.date))
    const total = key=>sum(rows,key)
    const unknown = total('unknown')
    const measured = total('calls')>0
    const net = total('samples')>0 && !unknown ? usd(total('savings_usd')-total('cost_usd')) : '—'
    const dates = [...new Set(rows.map(row=>row.date))].sort().reverse()
    const field = (key,title,value,set)=>el('label',{},title,el('input',{'data-key':'govern-'+key,type:'date',value,onchange:e=>update(()=>set(e.target.value))}))
    return el('article',{},line(el('h2',{},tr('按日期汇总','Daily results')),
      picker('period',tr('范围 ','Range '),[['7',tr('近 7 天','7 days')],['30',tr('近 30 天','30 days')],['0',tr('自定义','Custom')]],String(period),
        v=>{period=Number(v);from ||= since;to ||= until})),
      !period && line(field('from',tr('开始 ','From '),from,v=>from=v),field('to',tr('结束 ','To '),to,v=>to=v)),
      !since || !until || since>until ? note(tr('请检查日期范围。','Check the date range.')) :
      !rows.length ? note(tr('暂无足够数据。','Insufficient data.')) : [
        el('div',{class:'metrics'},
          metric(tr('压缩率','Reduction'),ratio(total('before'),total('after')),join(tr('压缩 ','Summaries ')+count(total('compact')),tr('新增知识 ','Knowledge ')+count(total('learn')))),
          metric(tr('明确引用','Cited'),count(total('cited')),join(tr('召回 ','Recall ')+count(total('recalls')),tr('展示 ','Shown ')+count(total('shown')))),
          metric(tr('已知成本','Known cost'),measured ? usd(total('cost_usd')) : '—',tr('未知调用 ','Unknown calls ')+count(unknown)),
          metric(tr('估算净收益','Est. net'),net,tr('有效对照 ','Matched pairs ')+count(total('samples')))),
        measured && note(join(tr('输入 ','Input ')+count(total('input_tokens')),tr('缓存 ','Cached ')+count(total('cached_tokens')),tr('输出 ','Output ')+count(total('output_tokens')),tr('Token 数未知的调用 ','Calls with unknown tokens ')+count(total('unknown_tokens')))),
        note(net==='—'?tr('对照不足或成本未知，无法估算净收益。','Insufficient matched pairs or missing costs.'):
          tr('样本内成本差额扣除同期治理及验证支出，不外推。','Matched savings less governance and validation spend. No extrapolation.')),
        el('div',{class:'govern-table'},el('table',{},el('thead',{},el('tr',{},[
          tr('日期','Date'),tr('压缩率','Reduction'),tr('新增知识','Knowledge'),tr('引用','Cited'),tr('已知成本','Known cost'),tr('样本','Pairs')
        ].map(k=>el('th',{},k)))),el('tbody',{},dates.map(d=>{
          const entries=rows.filter(r=>r.date===d)
          return el('tr',{},[d,ratio(sum(entries,'before'),sum(entries,'after')),count(sum(entries,'learn')),count(sum(entries,'cited')),
            sum(entries,'calls')?usd(sum(entries,'cost_usd')):'—',count(sum(entries,'samples'))].map(n=>el('td',{},n)))
        })))),
        el('details',{'data-key':'reuse'},el('summary',{},tr('复用明细','Reuse events')),
          list(metrics?.reuse).filter(r=>scope(project,r) && Date.parse(r.at) && includes(day(new Date(r.at))))
            .map(r=>note(join(time(r.at),r.project,r.task,r.id,state(r.stage),r.session))))])
  }

  function quality({report,project}) {
    const rows = list(report.jobs.metrics?.quality).filter(r=>scope(project,r))
    const ops = report.operations.filter(o=>scope(project,o) && ['compact','learn'].includes(o.kind) && o.active && !o.stale && o.tasks?.length===1)
    return el('article',{},el('h2',{},tr('质量与专项验证','Quality and targeted checks')),
      note(tr('明确错误停止复用，疑似问题追加验证。手动和自动验证共用验证额度。','Confirmed errors block reuse. Suspect results need another check. Manual and automatic checks share one validation limit.')),
      !ops.length && note(tr('没有可验证的单任务成果。','No eligible single-task results.')),
      ops.map(op=>{
        const last = rows.find(r=>r.id===op.id && r.status==='failed') || rows.find(r=>r.id===op.id)
        return line(el('strong',{},join(op.id,op.title || op.tasks[0])),last && state(last.status),
          last?.status==='failed'?el('span',{class:'bad'},tr('已停用','Blocked')):
          command('validate-'+op.id,tr('专项验证','Validate'),join(op.id,op.project,report.jobs.provider,tr('使用验证额度进行隔离对照？','Run an isolated comparison against the validation budget?')),
            ()=>({command:'validate',id:op.id}),report.paused))
      }),
      el('h3',{},tr('判定历史','Verdict history')),
      rows.length ? rows.map(r=>note(join(time(r.at),r.project,r.task,r.id,state(r.status),r.reason))) : note(tr('暂无验证记录。','No checks yet.')))
  }

  return {
    initial:()=>{const result=first;first=false;return result},reset,resetDraft:()=>{draft=null},
    receipt,start,tabs,view:data=>({batches,trends,quality,policy})[data.tab](data)
  }
}
