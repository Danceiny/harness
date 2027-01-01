// One engineer-wide reading, kept in memory only. Never interpret session
// excerpts as markup, commands, task links or a request to dispatch work.
import { jobViews } from './govern-jobs.js'
import { queueStep } from './model.js'

const pageSize = 25
const list = value => Array.isArray(value) ? value : []
const count = value => Number.isSafeInteger(value) ? value.toLocaleString() : '—'
const date = at => Date.parse(at) || 0
const newest = (a,b) => date(b.at) - date(a.at)
const join = (...values) => values.filter(Boolean).join(' · ')

export function governDesk({el,button,tr,draw,wrong,refresh,board,openTask,clock,live,stale,invoke,menu}) {
  let report, pending, busy = false, issue = '', receipt = '', epoch = 0
  let tab = 'operations', project = '', offset = 0
  const line = (...children) => el('div',{class:'team-line'},children)
  const note = (...children) => el('p',{class:'dim'},children)
  const alert = text => text && el('p',{class:'issue',role:'alert'},text)
  const time = at => date(at) ? clock(at) : ''
  const cancel = () => { pending = null }
  let readAt, outdated = false, polling = false
  const locked = () => stale() || outdated
  const jobs = jobViews({el,button,tr,draw,line,note,time,join,count,list,openTask,command,cancel})
  function reset() {
    jobs.reset()
    readAt = null
    outdated = false
    epoch++
    report = pending = null
    busy = false
    project = issue = receipt = ''
    tab = 'operations'
    offset = 0
  }

  async function reload(change, refreshBoard = false) {
    if (!live() || (change && (locked() || change !== pending))) return
    if (busy) return draw()
    const seq = ++epoch
    busy = true
    issue = receipt = ''
    cancel()
    draw()
    try {
      if (change) {
        try {
          const result = await invoke(change.action==='batch'
            ? {action:'batch',request:change.request,confirmed:true} : change)
          if (seq !== epoch || !live()) return
          if (change.action==='batch' && change.request.command==='policy') jobs.resetDraft()
          if (change.action==='batch' && ['start','validate'].includes(change.request.command)) tab='batches'
          receipt = change.action==='batch' ? jobs.receipt(result,change.request) :
            result?.busy ? tr('另一批正在整理中。','A batch is already running.') :
            join(tr('操作已记录','Action recorded'),result?.task || list(result?.withdrawn).join(', ') || change.id)
        } catch (error) {
          if (seq !== epoch || !live()) return
          issue = wrong(error)
        }
        // A stale revision or a timeout also invalidates the old selection.
        await refresh('write')
        if (seq !== epoch || !live()) return
      }
      if (!change && (refreshBoard || stale())) await refresh()
      if (seq !== epoch || !live()) return
      const value = await invoke({action:'overview'})
      if (seq !== epoch || !live()) return
      if (value?.schema !== 1 || typeof value.enabled !== 'boolean' || !Array.isArray(value.operations) ||
          !Array.isArray(value.history?.backlog)) throw Error(tr('治理数据格式不兼容','Incompatible governance data'))
      report = value
      readAt = new Date().toISOString()
      outdated = false
    } catch (error) {
      if (seq === epoch) {
        issue = join(issue,wrong(error))
        outdated = true
      }
    } finally {
      if (seq === epoch) {
        busy = false
        if (live()) draw()
      }
    }
  }

  // Passive updates cannot supersede a user action, even when a write,
  // navigation or account change occurs while the overview is in flight.
  async function poll() {
    if (!live() || locked() || busy || pending || polling || !report?.jobs) return
    const seq = epoch
    polling = true
    try {
      const value = await invoke({action:'overview'})
      if (seq!==epoch || !live() || pending || locked()) return
      if (!value?.jobs || value.schema!==1 || !Array.isArray(value.history?.backlog) ||
          typeof value.enabled!=='boolean' || !Array.isArray(value.operations))
        throw Error(tr('治理数据格式不兼容','Incompatible governance data'))
      readAt = new Date().toISOString()
      if (JSON.stringify(report)===JSON.stringify(value)) return
      report = value
      draw()
    } catch(error) {
      if(seq===epoch && live() && !pending) {
        outdated = true
        issue = wrong(error)
        draw()
      }
    } finally { polling = false }
  }

  function command(key,label,prompt,make,blocked=false) {
    const disabled = busy || locked() || !report.enabled || blocked
    if (pending?.action==='batch' && pending.key===key) {
      const change = pending
      return el('div',{class:'govern-confirm'},el('span',{},change.prompt),
        button(key+'-cancel',tr('取消','Cancel'),()=>{cancel();draw()}),
        button(key+'-confirm',tr('确认','Confirm'),()=>reload(change),{class:'primary',disabled}))
    }
    return button(key,label,()=>{
      if (disabled || busy || locked() || !live()) return
      const request = make()
      pending = {action:'batch',confirmed:true,request,key,prompt}
      draw()
    },{disabled})
  }

  // A confirmation belongs to one row of one reading. Redraws do not replace
  // the captured id or revision with the row now occupying the same position.
  function action(name, label, prompt, row) {
    const key = 'govern-'+name+(row ? '-'+row.id : '')
    const disabled = busy || locked() || Boolean(row && !row.revision) ||
      (name !== 'enable' && !report.enabled) || (name === 'history-promote' && report.paused)
    if (pending?.action === name && pending.id === row?.id) {
      const request = pending
      return el('div',{class:'govern-confirm'},el('span',{},prompt),
        button(key+'-cancel',tr('取消','Cancel'),()=>{cancel();draw()}),
        button(key+'-confirm',tr('确认','Confirm'),()=>reload(request),{class:'primary',disabled}))
    }
    return button(key,label,()=>{
      if (disabled || busy || locked() || !live()) return
      pending = {action:name,confirmed:true}
      if (row) Object.assign(pending,{id:row.id,revision:row.revision})
      draw()
    },{disabled})
  }

  function operation(row, known) {
    const kinds = {
      queue:tr('调度决定','Queue decision'),
      merge:tr('合并','Merge'), deferred:tr('协调中，暂缓合并','Coordinating · merge deferred'),
      related:tr('关联','Related'), compact:tr('上下文压缩','Compact'),
      learn:tr('知识蒸馏','Distillation'), separate:tr('保持独立','Kept separate')
    }
    const kind = Object.hasOwn(kinds,row.kind) ? kinds[row.kind] : row.kind
    const scope = {task:tr('任务','Task'),project:tr('项目','Project'),general:tr('通用','General')}
    const blocked = list(report.jobs?.metrics?.quality).some(r=>r.id===row.id && r.status==='failed')
    const status = blocked ? tr('质量不达标，已停用','Quality failure · reuse blocked') : row.stale ? tr('来源有变，停止复用','Source changed · reuse suspended') :
      row.active ? '' : row.undone_at ? tr('已撤销','Undone') : tr('已失效','Inactive')
    return el('article',{},
      note(join(kind,row.project,Object.hasOwn(scope,row.scope) && scope[row.scope],time(row.at),status)),
      el('h3',{},row.title || row.id),el('p',{},row.reason),
      row.leader && note(tr('主任务 ','Lead task '),row.leader),
      !row.stale && (row.kind==='queue' ? note(queueStep({queue_action:row.scope,queue_until:row.text},tr,clock))
        : row.text && el('div',{class:'govern-quote'},row.text)),
      line(list(row.tasks).map(id=>known.has(id)
        ? button('govern-task-'+row.id+'-'+id,id,()=>openTask(id))
        : el('code',{},id)),
        row.active && row.reversible && action('undo',tr('撤销此项','Undo'),
          tr('撤销此项及依赖它的整理记录？','Undo this change and dependent records?'),row)),
      el('details',{'data-key':'basis-'+row.id},el('summary',{},tr('核对依据','Review sources')),
        note(join(row.id,row.revision,row.scope)),
        list(row.tasks).map(id=>note(join(id,row.versions?.[id]))),
        list(row.depends).length > 0 && note(tr('依赖 ','Depends on '),row.depends.join(', '))))
  }

  function backlog(row) {
    return el('article',{},
      note(join(row.project,time(row.at),row.source,row.turn && tr('第 '+row.turn+' 轮','Turn '+row.turn))),
      el('h3',{},row.title),row.quote && el('blockquote',{class:'govern-quote'},row.quote),
      el('p',{},row.reason),
      line(action('history-promote',tr('转入任务','Create task'),
        tr('将此待办转入所属项目的任务列表？','Create a task in the original project?'),row),
        action('history-undo',tr('撤销补登记','Undo registration'),
          tr('撤销这条补登记，保留原始会话？','Undo registration and keep the original session?'),row)))
  }

  function retention(data, pins) {
    const preview = data?.last_preview
    return [
      note(tr('全局预览统计过期证据和会话，不会删除任何文件。','Preview expired evidence and sessions across all projects. No files will be deleted.')),
      line(action('retention-preview',tr('更新预览','Update preview'),
        tr('重新统计所有项目的过期证据和会话？','Recount expired evidence and sessions for all projects?'))),
      preview && [
        el('h3',{},tr('上次预览','Last preview')),
        [[tr('受保护','Protected'),'protected'],[tr('可清理','Eligible for cleanup'),'eligible']].map(([label,name])=>
          line(el('strong',{},label),join(count(preview[name+'_days'])+tr(' 天证据',' days of evidence'),
            count(preview[name+'_bytes'])+' B',count(preview[name+'_sessions'])+tr(' 条会话',' sessions'))))],
      note(tr('手动保护的证据','Pinned evidence'),' · ',count(pins.length)),
      pins.slice(offset,offset+pageSize).map(([id,reason])=>line(el('code',{},id),String(reason))),
      alert(data?.error)]
  }

  function page() {
    const head = el('header',{class:'impact-head'},menu(),el('h1',{},tr('任务治理','Task governance')),
      button('govern-refresh',tr('刷新','Refresh'),()=>reload(null,true),{disabled:busy}))
    const wrap = (...content) => el('section',{class:'impact-page governance','data-row':JSON.stringify([tab,project,offset]),'aria-busy':String(busy)},
      el('div',{class:'impact-inner'},head,
        alert(issue),receipt && el('p',{role:'status'},receipt),
        outdated && readAt && note(tr('刷新失败，只读快照','Refresh failed · read-only snapshot'), ' · ',time(readAt)),
        stale() && note(tr('任务面板不可用，暂时只能查看。','Board unavailable. Read only.')),
        busy && note(tr('正在读取本机记录…','Reading local records…')),content))
    if (!report) return wrap()
    const {enabled,paused,history,stats,operations,knowledge,notices,batch} = report
    const running = enabled && !paused
    const projects = [...new Set([...operations,...history.backlog,...list(knowledge)].map(row=>row.project).filter(Boolean))].sort()
    if (report.jobs) {
      for (const id of list(report.jobs.projects)) if (id && !projects.includes(id)) projects.push(id)
      projects.sort()
      if (!project && projects.length===1 && tab!=='policy') project=projects[0]
    }
    if (project && !projects.includes(project) && project!=='*') { project='';jobs.resetDraft(); cancel() }
    const filter = rows => rows.filter(row=>!project || project==='*' || row.project===project).sort(newest)
    const rows = filter(operations)
    const tables = {
      operations:[tr('整理记录','Activity'),rows],
      history:[tr('历史待办','Backlog'),filter(history.backlog)],
      compact:[tr('上下文压缩','Compact'),rows.filter(row=>row.kind==='compact' && row.active && !row.stale)],
      knowledge:[tr('知识','Knowledge'),filter(list(knowledge))],
      retention:[tr('证据保留','Retention'),Object.entries(report.retention?.pins ?? {})],
    }
    if (report.jobs && tab==='operations' && jobs.initial()) tab='batches'
    if (!report.jobs && !tables[tab]) tab='operations'
    const entries = tables[tab]?.[1] || []
    if (offset >= entries.length) offset = 0
    const known = new Set([...(board()?.open || []),...(board()?.closed || [])].map(t=>t.id))
    const move = (name,folder,index=0)=>{cancel();if(project!==folder)jobs.resetDraft();tab=name;project=folder;offset=index;draw()}
    const all = tr('所有项目','All projects')
    const metric = (label,number,hint) => el('div',{class:'metric'},el('div',{},label),el('strong',{},count(number)),note(hint))
    return wrap(
      report.jobs && el('div',{class:'govern-tools'},
        el('label',{},tr('执行范围 ','Scope '),el('select',{'data-key':'govern-project',
          onchange:e=>move(tab,e.target.value)},['',...projects,'*'].map(value=>el('option',{value,selected:value===project},
            value==='*'?tr('全部已授权项目','All authorized projects'):value || tr('选择项目','Select project'))))),
        running && jobs.start(project,report.jobs)),
      line(el('strong',{},running ? tr('本地治理已启用','Local governance on') :
        paused ? tr('自动整理已暂停','Automatic governance paused') : tr('自动整理未启用','Automatic governance off')),
        !report.jobs && running && action('tick',tr('整理下一批','Run next batch'),tr('扫描下一批本地任务和历史会话？','Scan the next batch of local tasks and sessions?')),
        running ? action('pause',tr('暂停全部自动整理','Pause all automation'),tr('暂停所有本地项目的自动整理？','Pause automatic governance for all local projects?')) :
          action('enable',paused ? tr('恢复','Resume') : tr('启用','Enable'),
            tr('允许分批整理本机所有项目及历史会话？历史待办不会自动派工。','Index all local projects and sessions in batches? Historical requests stay unassigned.'))),
      !enabled && note(tr('启用后分批索引本机项目和历史会话。Agent 核对原始请求，再判断能否合并、压缩或提炼知识。',
        'Index local projects and sessions in batches. The agent checks the original requests before grouping tasks, summarizing context or extracting knowledge.')),
      board()?.channels && !board().channels.includes('desktop') &&
        note(tr('首次启用、暂停或转入历史待办前，请在自己的终端运行 ','To enable, pause or create tasks from history, run this once in your own terminal '),
          el('code',{},'harness auth channel desktop')),
      batch?.at && note(join(tr('上次扫描 ','Last scan ')+time(batch.at),count(batch.checked)+tr(' 个任务',' tasks'),
          count(batch.history_scanned)+tr(' 条会话',' sessions'))),
      alert(batch?.history_error),
      !report.jobs && el('div',{class:'metrics'},
        metric(tr('本地任务','Local tasks'),stats?.tasks,count(stats?.projects)+tr(' 个项目',' projects')),
        metric(tr('待核对任务','Tasks to review'),stats?.pending,tr('全部项目','All projects')),
        metric(tr('已索引会话','Indexed sessions'),history.error ? null : history.sessions,
          history.error ? '—' : count(history.states?.reviewed ?? 0)+tr(' 条已核对',' reviewed')),
        metric(tr('历史待办','Backlog'),history.error ? null : history.backlog.length,tr('不自动派工','No automatic dispatch'))),
      alert(history.error),list(notices).slice(0,10).map(alert),
      list(notices).length > 10 && note(tr('另有 ','Plus '),notices.length-10,tr(' 条提醒',' more notices')),
      report.jobs && el('div',{class:'range'},jobs.tabs().map(([key,label])=>
        button('govern-tab-'+key,label,()=>move(key,project),{'aria-pressed':String(tab===key)}))),
      report.jobs && !tables[tab] && jobs.view({report,tab,project,known,move}),
      report.jobs && el('h2',{},tr('任务与证据','Tasks and evidence')),
      el('div',{class:'govern-tools'},
        el('div',{class:'range'},Object.entries(tables).map(([key,[label,items]])=>
          button('govern-tab-'+key,join(label,key!=='retention' && String(items.length)),()=>move(key,project),{'aria-pressed':String(tab===key)}))),
        !report.jobs && tab!=='retention' && el('select',{'data-key':'govern-project','aria-label':tr('按项目筛选','Filter by project'),
          onchange:event=>move(tab,event.target.value)},['',...projects].map(value=>el('option',{value,selected:value===project},value || all)))),
      tab==='history' && [
        note(tr('来自历史会话的原始请求仅供核对。确认转入后才会创建任务。','Check each excerpt against the original request. Only confirmation creates a task.')),
        note(join(tr('待核对 ','Pending ')+count(history.states?.pending ?? 0),tr('排队中 ','Queued ')+count(history.states?.queued ?? 0),
          tr('延后 ','Deferred ')+count(history.states?.deferred ?? 0),tr('不可读 ','Unreadable ')+count(history.states?.unreadable ?? 0),
          tr('未读取 ','Unread ')+count(history.unread),tr('已排除 ','Excluded ')+count(history.excluded),time(history.discovered_at))),
        history.import_unread > 0 && alert(tr('导入时未能读取的记录 ','Failed imports ')+count(history.import_unread)),
        history.failed_projects > 0 && alert(tr('未能导入的项目 ','Projects not imported ')+count(history.failed_projects))],
      tables[tab] && (tab==='retention' ? retention(report.retention,entries) :
        entries.length ? entries.slice(offset,offset+pageSize).map(row=>tab==='history' ? backlog(row) : operation(row,known)) :
          note(tr('当前范围内暂无记录。','No records in this view.'))),
      entries.length > pageSize && line(
        button('govern-prev',tr('上一页','Previous'),()=>move(tab,project,offset-pageSize),{disabled:!offset}),
        (offset+1)+'–'+Math.min(offset+pageSize,entries.length)+' / '+entries.length,
        button('govern-next',tr('下一页','Next'),()=>move(tab,project,offset+pageSize),{disabled:offset+pageSize>=entries.length})))
  }
  return {page,reload,reset,cancel,poll}
}
