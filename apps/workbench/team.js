import { resumeText } from './attention.js'
import { canRunNext } from './model.js'

const date = t => t ? new Date(typeof t === 'number' ? 1000*t : t).toLocaleString() : ''
const stamp = t => new Date(t - new Date(t).getTimezoneOffset()*60000).toISOString().slice(0,16)
const value = (key,label,initial='',max=160,extra={}) => ({key,label,initial,max,...extra})
const optional = (key,label,initial='',max=160) => value(key,label,initial,max,{optional:true})
const code = (key,label) => value(key,label,'',32000,{type:'textarea'})
const check = (key,label,initial) => value(key,label,initial,0,{type:'checkbox'})

export function teamDesk({el,button,tr,invoke,board,draw,say,wrong,refresh,openTask,select,menu,live}) {
  const modal = el('dialog',{class:'team-dialog','aria-labelledby':'team-title'})
  document.body.append(modal)
  const call = (action,data={}) => invoke('team',{input:{action,...data}})
  const line = (...children) => el('div',{class:'team-line'},children)
  const note = (...children) => el('p',{class:'dim'},children)
  const primary = {class:'primary'}
  const title = (text,...actions) => line(el('h2',{},text),actions)
  const card = (...nodes) => el('section',{class:'team-section'},nodes)
  const failure = text => el('p',{class:'bad',role:'alert'},text)
  let team, claims=[], error='', offline='', reading=false, saving=false, epoch=0
  async function reload(force=false) {
    if (!live() || (!force && (reading || saving))) return
    const before=JSON.stringify([team,claims,error,offline])
    const seq = ++epoch
    reading = true
    try {
      const fresh = await call('snapshot')
      if (seq!==epoch) return
      if (fresh.team !== team?.team || fresh.name !== team?.name || !fresh.joined || fresh.waiting) claims=[]
      team=fresh
      error=offline=''
      if (fresh.joined && !fresh.waiting) {
        try {
          const result = await call('claim_list')
          if (seq===epoch) claims=result.claims
        } catch(e) { if (seq===epoch) offline=wrong(e) }
      }
    } catch(e) { if (seq===epoch) { team=undefined; claims=[]; error=wrong(e) } }
    finally {
      if (seq===epoch) {
        reading=false
        if (force || before!==JSON.stringify([team,claims,error,offline])) draw()
      }
    }
  }

  // Keep drafts across redraws, discard secrets on close.
  modal.addEventListener('cancel',e=>{if (saving) e.preventDefault()})
  modal.addEventListener('close',()=>{if (!modal.open) modal.replaceChildren()})
  function form(heading,description,fields,submit,run) {
    const warning = failure('')
    let retry=false, correction
    const cancel = button('dismiss-form',tr('取消','Cancel'),()=>modal.close())
    const apply = el('button',{type:'submit',class:'primary','data-key':'submit-form'},submit)
    const controls = fields.map(f=>{
      const props = {name:f.key,'data-key':'field-'+f.key,required:!f.optional && f.type!=='checkbox',
        maxlength:f.max || undefined,autocomplete:'off',spellcheck:'false',min:f.min,max:f.upper,placeholder:f.placeholder}
      const input = f.options ? el('select',props,f.options.map(([v,l])=>el('option',{value:v},l))) :
        f.type==='textarea' ? el('textarea',props) : el('input',{...props,type:f.type||'text'})
      if (f.type==='checkbox') input.checked=!!f.initial
      else if (!f.options || f.initial) input.value=f.initial
      return {input,f}
    })
    const body = el('form',{},el('h2',{id:'team-title'},heading),description && note(description),
      controls.map(({input,f})=>el('label',{class:f.type==='checkbox'?'team-check':''},f.label,input)),warning,line(cancel,apply))
    // The Orca frame can run scripts but cannot submit forms. Handle the
    // submit button (including implicit Enter) before native submission.
    body.addEventListener('submit',event=>event.preventDefault())
    apply.addEventListener('click',async event=>{
      event.preventDefault()
      if (saving || !live() || !body.reportValidity()) return
      warning.textContent=''
      const data={}
      for (const {input,f} of controls) {
        const v = input.value.trim()
        if (!v && !f.optional && f.type!=='checkbox') return input.focus()
        data[f.key] = f.type==='checkbox' ? input.checked : f.type==='number' ? Number(v) :
          f.type==='datetime-local' && v ? (f.key==='deadline' ? Math.floor(new Date(v).getTime()/1000) : new Date(v).toISOString()) : v
      }
      saving=true
      correction=undefined
      apply.textContent=tr('正在提交…','Submitting…')
      body.setAttribute('aria-busy','true')
      for (const control of body.elements) control.disabled=true
      try {
        const next = await run(data)
        modal.close()
        if (live() && typeof next==='function') next()
      } catch(e) {
        const error=wrong(e)
        retry=true
        if (error.includes('Use one line within the field limit')) {
          correction=controls.find(({input})=>/\p{Cc}/u.test(input.value.trim()))
          warning.textContent=correction
            ? tr('「'+correction.f.label+'」含有制表符或换行，请替换为空格后重试。',
              'Replace tabs or line breaks in '+correction.f.label+' with spaces and retry.')
            : tr('请把内容缩短到输入框允许的长度，并保持为一行。','Use one line within the field limit.')
        } else warning.textContent=error.includes('Refresh the board first')
          ? tr('工作台已变化。草稿已保留，请重试。','The board changed. Your draft is here. Try again.') : error
        // A rejected write invalidates the worker snapshot too. Polls pause
        // while a dialog is open, so recover explicitly without replaying it.
        apply.textContent=tr('正在更新工作台…','Refreshing…')
        reload(true)
        await refresh('restore')
      } finally {
        saving=false
        apply.textContent=retry ? tr('重试','Retry') : submit
        body.removeAttribute('aria-busy')
        for (const control of body.elements) control.disabled=false
        if (modal.open && correction) {
          const {input}=correction
          input.focus()
          const index=input.value.search(/\p{Cc}/u)
          if (index>=0 && input.type==='text') input.setSelectionRange(index,index+1)
        }
      }
    })
    modal.replaceChildren(body)
    if (!modal.open) modal.showModal()
    controls[0]?.input.focus()
    if (!fields.length) cancel.focus()
  }
  function show(heading,description,text) {
    const copy = button('copy-text',tr('复制','Copy'),async()=>{
      try { await navigator.clipboard.writeText(text); copy.textContent=tr('已复制','Copied') }
      catch { area.select() }
    },primary)
    const area=el('textarea',{readonly:true,rows:10,'aria-label':heading,'data-key':'output'})
    area.value=text
    modal.replaceChildren(el('h2',{id:'team-title'},heading),note(description),area,
      line(button('close-text',tr('关闭','Close'),()=>modal.close()),copy))
    if (!modal.open) modal.showModal()
  }
  async function write(action,data) {
    if (!team?.enabled && !board()?.channels?.includes('desktop')) await invoke('setup_approvals')
    const result = await call(action,{...data,confirmed:true})
    if (result.issues?.length) say(result.issues.join(' · '), 'error')
    // Personal writes do not change the team. Never keep a capture
    // dialog waiting on a remote claim list.
    if (action!=='capture' && action!=='checkpoint') reload(true)
    const apply=modal.querySelector('[data-key="submit-form"]')
    if (apply) apply.textContent=tr('已保存，更新中…','Saved, refreshing…')
    await refresh('write')
    return result
  }
  function change(action,label,description,fields=[],fixed={},after) {
    return ()=>form(label,description,fields,label,async data=>{
      const result=await write(action,{...data,...fixed})
      if (after) return ()=>after(result)
    })
  }
  const act = (key,label,...args) => button(key,label,change(key,label,...args))

  const project = initial => ({...optional('project',tr('项目 / 子项目（选填）','Project / subproject (optional)'),initial,80),
    placeholder:tr('供应商能力 / 美团接入','Supplier coverage / Meituan')})
  const commitment = iso => ({...optional('commitment',tr('承诺交付时间（选填）','Promised delivery (optional)'),iso?stamp(Date.parse(iso)):'',32),type:'datetime-local'})
  const capture = initial => change('capture',tr('记一件事','Capture'),
    tr('先记下想解决的问题，稍后再决定谁来跟进。','Start with a problem. Decide who takes it on later.'),
    [value('title',tr('想解决什么？','What needs attention?')),project(initial)],{},r=>openTask(r.task,true))
  function checkpoint(t) {
    return change('checkpoint',tr('记录进展','Update progress'),t.title,[
      optional('message',tr('新进展或决定','Progress or decision'),'',800),
      optional('next',tr('下一步（留空保留原记录）','Next step (blank keeps current)'),'',320),
      project(t.attention?.project),commitment(t.attention?.commitment),check('personal',tr('下一步由我跟进，放在工作台','Keep my next action on the workbench'),t.attention?.personal)
    ],{task:t.id})
  }

  function compact(t,doc) {
    if (!doc?.compact) return null
    const c=doc.compact
    const generate=async()=>{
      try {
        const r=await call('compact',{task:t.id})
        if (r.task!==t.id || !r.brief) throw new Error(tr('请刷新任务','Refresh task'))
        show(tr('Compact · 接续简报','Compact · Resume brief'),
          tr('包含本机路径、授权和验收信息。仅供本人接续，复制前请核对。','Includes local paths, authorization and checks. Review before copying for personal use.'),
          resumeText(t,{...doc,path:r.path},r.brief,tr))
      } catch(e) { say(wrong(e), 'error') }
    }
    const next=t.blocked?.need || !canRunNext(t) ? '' : c.next
    const context=[c.decisions,c.checkpoint || c.current,c.plan].filter(Boolean)
    return el('section',{class:'compact-box'},
      line(el('strong',{},tr('Compact · 接续摘要','Compact · Handoff')),
        !t.closed && button('compact',tr('生成接续简报','Generate brief'),generate)),
      next && el('p',{},el('strong',{},tr('下一步','Next')), '　',next),
      (context.length>0 || (!next && c.next)) && el('details',{'data-key':'compact-context'},
        el('summary',{},tr('决定与最近进展','Decisions and recent progress')),
        [...new Set([!next && c.next!==t.blocked?.need && c.next,...context].filter(Boolean))].map(text=>note(text))),
      !c.next && !t.blocked?.need && !context.length && note(tr('还没有接续记录。可记录进展和下一步。','Record progress and a next step to resume later.')),
      c.open?.length > 0 && el('details',{'data-key':'compact-open'},
        el('summary',{},tr('仍需验收','Open checks'),' · ',c.open.length),
        c.open.map(i=>el('p',{},i.id,'　',i.text))),
      t.steps?.length > 0 && el('details',{'data-key':'compact-steps'},
        el('summary',{},tr('执行分支','Execution branches'),' · ',t.steps.length),
        t.steps.map(step=>line(button('step-'+step.id,step.title,()=>openTask(step.id)),step.blocked && tr('受阻','Blocked')))))
  }

  const claimLabel = c => ({
    open:tr('开放认领','Open to claim'),expired:tr('到期未认领','Review due'),
    claimed:tr('已接手','Claimed'),reported:tr('已交付结果','Reported'),parked:tr('已搁置','Parked')
  })[c.status]
  const transferLabel = t => ({
    parking:tr('冻结中','Freezing'),offered:tr('待接收','Offered'),accepted:tr('等待文件','Awaiting files'),
    importing:tr('导入中','Importing'),sent:tr('文件已发出','Files sent'),done:tr('已交接','Transferred'),
    back:tr('已收回','Returned'),refused:tr('已拒绝','Declined'),cancelled:tr('已撤回','Withdrawn')
  })[t.stage] || t.stage
  function rows() {
    if (!team?.joined || team.waiting) return []
    const items=[]
    for (const c of claims) {
      const initiated=c.author===team.name, mine=c.owner===team.name
      items.push({kind:'shared',key:'claim:'+c.id,id:c.id,task:c.task,title:c.title,claim:c,project_name:c.project,deadline:c.commitment,
        available:!initiated && ['expired','open'].includes(c.status),initiated,mine,delegated:!!c.owner,
        actionable:!offline && ((initiated && c.status==='expired') || (mine && c.status==='claimed')),
        name:claimLabel(c)+' · @'+(c.owner || c.author)})
    }
    for (const t of team.transfers) {
      if (['done','back','refused','cancelled'].includes(t.stage)) continue
      items.push({kind:'shared',key:'transfer:'+t.id,id:t.id,task:t.task,title:t.title,transfer:t,
        actionable:t.way==='in' && t.stage==='offered',name:transferLabel(t)+' · @'+t.other})
    }
    for (const p of team.progress.items) {
      const author=p.engineer?.name || p.engineer?.id
      if (claims.some(c=>c.author===author && c.task===p.id)) continue
      items.push({kind:'shared',key:`shared:${author}:${p.id}`,id:p.id,title:p.title,progress:p,
        updated:p.source?.generated_at,name:'@'+author+(p.source?.stale?tr(' · 待同步',' · Stale'):'')})
    }
    return items
  }
  const review = () => value('deadline',tr('无人认领时何时提醒我','Review if unclaimed at'),
    stamp(Date.now()+86400000),40,{type:'datetime-local',min:stamp(Date.now()+60000)})
  const warning = () => offline && failure(tr('归属暂时无法核实，显示上次记录。','Ownership unavailable. Showing the last snapshot.')+' '+offline)
  function detail(r) {
    if (r.progress) {
      const p=r.progress
      return [note(r.name,' · ',date(p.source?.generated_at)),el('p',{},p.state,'　',p.blocked?.need || p.blocked?.reason),p.deadline && note(date(p.deadline))]
    }
    if (r.transfer) return transfer(r.transfer)
    const c=r.claim
    const params={id:c.id,version:c.version}
    const confirm=`${c.title} · @${c.author} · v${c.version}`
    return card(title(claimLabel(c)),note(tr('发起人','Author'),' @',c.author,'　',c.owner ? tr('负责人','Owner')+' @'+c.owner : tr('复查时间','Review')+' '+date(c.deadline)),
      c.project && note(c.project),c.commitment && note(tr('承诺交付','Delivery'),' · ',date(c.commitment)),c.result && el('p',{},c.result),
      c.status==='reported' && !c.result && note(tr('等待同步结果正文','Waiting for result text')),
      warning(),!offline && line(
        r.available && act('claim_take',tr('我来接手','Claim'),confirm,[],params),
        r.initiated && ['open','expired'].includes(c.status) && act('claim_park',tr('暂时搁置','Park'),confirm,[],params),
        r.initiated && c.status==='parked' && act('claim_reopen',tr('重新开放','Reopen'),confirm,[review()],params),
        r.mine && c.status==='claimed' && act('claim_result',tr('交付结果','Report result'),confirm,
          [value('result',tr('对可见成员公开的结果','Result visible to eligible members'),'',500)],params)))
  }

  function transfer(t) {
    const label = `${t.title} · @${t.other} · ${t.task}`
    const params={id:t.id}
    return card(title(transferLabel(t)),note(label),t.note && note(t.note),
      t.stage==='offered' && (t.way==='in' ? line(
        act('accept',tr('接收交接','Accept transfer'),label,[value('root',tr('本机项目文件夹的绝对路径','Local project folder (absolute path)'),'',1024)],params),
        act('refuse',tr('拒绝','Decline'),label,[],params)) :
        act('cancel',tr('撤回交接','Withdraw transfer'),label,[],params)))
  }
  function controls(t,doc) {
    const joined=team?.joined && !team.waiting && !t.closed
    const linked=t.related || rows().filter(r=>r.initiated && r.task===t.id)
    const peers=joined && team.members.filter(m=>m.name!==team.name)
    const paused=team?.wake?.paused.includes(t.id)
    return [
      !t.closed && line(button('checkpoint',tr('记录进展','Update progress'),checkpoint(t),primary),
        joined && !linked.length && !offline && act('claim_publish',tr('开放认领','Offer for claim'),
          tr('团队服务将登记标题、编号、项目和时间。请核对可公开内容。','Review title, ID, project and dates before sharing.')+' '+t.id,
          [value('title',tr('团队可见的结果','Public outcome'),t.title),project(t.attention?.project),commitment(t.attention?.commitment || t.deadline),review()],{task:t.id},()=>openTask(t.id)),
        joined && peers.length>0 && !linked.length && act('offer',tr('指定交接','Transfer'),
          tr('发送任务包并冻结本机副本。接收方确认后才能继续。','Offer a task bundle and freeze the local copy pending acceptance.')+' '+t.title,
          [value('to',tr('交给','Recipient'),'',32,{options:peers.map(m=>[m.name,'@'+m.name])})],{task:t.id}),
        joined && team.wake?.enabled && act('pause_wake',paused?tr('恢复唤醒','Resume wake'):tr('暂停唤醒','Pause wake'),t.title,[],{task:t.id,paused:!paused})),
      linked.map(detail),compact(t,doc)]
  }

  function ticket(r) {
    show(tr('一次性邀请','Single-use invitation'),`@${r.name} · ${r.team} · ${date(r.expires)} `+
      tr('仅交给指定成员。','Share only with the intended member.'),r.invitation)
  }
  const person = () => value('name',tr('成员代号（小写字母、数字和短横线）','Member ID (lowercase, digits, hyphens)'),'',32)
  const org = () => optional('org',tr('组织（选填）','Organization (optional)'),'',64)
  const label = () => optional('label',tr('本机团队名称（选填）','Local team label (optional)'),'',100)
  function join() {
    form(tr('加入团队','Join team'),'', [code('invitation',tr('粘贴邀请','Paste invitation'))],tr('核对邀请','Review invitation'),async data=>{
      const p=await call('preview',data)
      return change('join',p.claim ? tr('接管团队','Take ownership'):tr('确认加入','Join'),
        [`@${p.name}`,p.org,p.team,p.server,date(p.expires),p.download].filter(Boolean).join(' · '),[label()],data)
    })
  }
  function setup() {
    const host = remote => {
      const action=remote?'server':'create'
      const text=remote?tr('在此部署团队服务','Deploy a server here'):tr('在本机创建团队','Create a local team')
      return button(action,text,change(action,text,tr('跨设备协作需要其他成员能访问的地址。启用虚拟网络会安装 EasyTier 和后台服务。仅本机使用时可关闭虚拟网络，填写 127.0.0.1:47394。','Use a reachable address across devices. The overlay installs EasyTier and background services. For local use only, turn it off and enter 127.0.0.1:47394.'),
        [...(remote?[]:[label()]),person(),org(),value('address',tr('服务地址和端口','Server address and port'),team.server || '',240,{placeholder:'192.168.1.20:47394'}),
          check('overlay',tr('启用虚拟网络','Enable network overlay'),true)],{},remote?ticket:null),!remote?primary:{})
    }
    return [
      card(title(tr('我的团队','My team')),note(tr('托管在本机，或使用同事、自有服务器生成的邀请。','Host locally or use an invitation from a teammate or your own server.')),
        line(!team.hosted && host(false),button('join',tr('使用邀请加入','Use invitation'),join))),
      card(title(tr('自有服务器','Self-hosted server')),note(team.server || tr('在目标机器上部署，然后在个人电脑上使用生成的邀请接管团队。','Deploy on the target machine. Use its invitation on your personal device to take ownership.')),host(true))]
  }
  function recovery(result) {
    form(tr('成员恢复码','Member recovery'),result.address,
      result.recovery.map(r=>({key:r.name,label:'@'+r.name,initial:r.code,type:'textarea',optional:true})),
      tr('关闭','Close'),async()=>{})
    modal.querySelectorAll('textarea').forEach(n=>{n.readOnly=true})
  }
  function migrate() {
    form(tr('迁移托管','Move team'),tr('使用新服务的首次接管邀请。预检将把成员和认领登记发送到目标服务。','Use the new server’s first ownership invitation. Preflight sends the roster and claims to the destination.'),
      [code('target',tr('目标服务邀请','Destination invitation'))],tr('预检','Check destination'),async data=>{
        const r=await write('migration_check',data)
        return change('migration_commit',tr('立即切换','Switch now'),
          `${r.address} · ${r.members} ${tr('位成员','members')} · ${r.claims} ${tr('条认领','claims')} · ${r.pending} ${tr('条待同步','pending')} `+
          tr('旧服务停止受理变更。离线成员上线后自动重连。','The old server will stop accepting changes. Offline members reconnect when back.'),
          [],{...data,revision:r.revision},recovery)
      })
  }

  function blackboard() {
    const publish = () => form(tr('写到黑板','Post to board'),tr('请核对团队可见的文字。到期后自动下架。','Review what the team can see. Posts expire automatically.'),
      [value('kind',tr('类型','Type'),'',20,{options:[['announcement',tr('公告','Announcement')],['decision',tr('决定','Decision')]]}),
        value('title',tr('标题','Title'),'',110),{...value('text',tr('内容','Details'),'',800),type:'textarea'},
        value('task',tr('关联事项（选填，仅公开编号）','Linked item (optional, ID only)'),'',160,
          {optional:true,options:[['',tr('不关联','None')],...board().open.map(t=>[t.id,t.title+' · '+t.id])]}),
        value('days',tr('展示天数','Days visible'),7,2,{type:'number',min:1,upper:14})],tr('核对范围','Review'),async d=>{
          const title=(d.kind==='decision'?tr('决定 · ','Decision · '):'')+d.title
          const text=d.text+(d.task?'\n\n'+d.task:'')
          return change('announce',tr('发布到黑板','Publish'),[team.label||team.team,title,text,`${d.days} ${tr('天','days')}`].join('\n'),[],{title,text,days:d.days})
        })
    const posts=team.announcements.filter(a=>a.expires*1000>Date.now())
    return [line(note(team.label||team.team),button('announce',tr('写到黑板','New post'),publish,primary)),
      posts.length ? posts.map(a=>card(title(a.title),el('p',{class:'post-body'},a.text),line(
        note('@',a.from,' · ',tr('到期','Expires'),' ',date(a.expires)),
        a.from===team.name && act('retract',tr('撤下','Retract'),a.title,[],{id:a.id})))) :
        card(note(tr('这里保留团队当前有效的决定和公告。','Current decisions and announcements appear here.')))]
  }

  function settings() {
    const w=team.wake
    const state={queued:tr('已排队','Queued'),running:tr('执行中','Running'),held:tr('暂缓','Held'),checked:tr('已核实','Checked'),skipped:tr('跳过','Skipped'),failed:tr('执行失败','Failed')}
    return [
      card(title(team.label||team.team,team.owner && act('invite',tr('邀请成员','Invite'),team.label||team.team,[person(),org()],{},ticket)),
        note('@',team.name,' · ',team.server),
        team.members.map(m=>line(el('strong',{},'@',m.name),m.org,m.owner && tr('负责人','Owner'),
          team.owner && !m.owner && act('remove',tr('移除','Remove'),`@${m.name} · ${team.team}`,[],{name:m.name}))),
        team.pending.map(p=>note('@',p.name,' · ',tr('等待加入，邀请到期','Invited until'),' ',date(p.expires)))),
      card(title(tr('共享范围','Sharing')),
        note(tr('仅发布进展摘要。停止后不再发送新摘要，其他人已收到的内容可能仍在本机。','Share progress summaries. Stopping prevents new updates. Earlier copies may remain on other devices.')),
        team.publish && team.sharing?.pending>0 && note(tr('等待自动重试','Pending automatic retry'),' · ',String(team.sharing.pending),' / ',String(team.sharing.total)),
        (team.progress.sources||[]).filter(s=>s.compact).map(s=>note('@',s.engineer.id,' · ',tr('摘要已精简，省略任务','Shortened summary, omitted tasks'),' ',String(s.compact.tasks),' · ',tr('省略待决事项','Omitted decisions'),' ',String(s.compact.decisions))),
        act('publish',team.publish?tr('停止共享','Stop sharing'):tr('共享进展摘要','Share progress'),team.team,[],{enabled:!team.publish})),
      w && card(title(tr('Agent 自动唤醒','Agent wake-up')),
        note(w.enabled?tr('核实答复到达后，可在授权范围内继续。','Continue within permissions on a verified reply.'):tr('当前关闭。启用后，仅新收到的核实答复可触发检查。','Off. Only new replies can trigger checks once enabled.')),
        line(act('enable_wake',w.enabled?tr('关闭唤醒','Disable wake'):tr('启用唤醒','Enable wake'),
          tr('只复查原任务。答复不会授予新权限。','Recheck only the original task. Replies grant no permission.'),
          w.enabled?[]:[value('daily_limit',tr('每日上限','Daily limit'),w.daily_limit || 5,2,{type:'number',min:1,upper:50})],{enabled:!w.enabled}),
          tr('今日','Today'),`${w.used} / ${w.daily_limit} · UTC`),
        w.events.slice(0,10).map(e=>el('details',{'data-key':'wake-'+e.task+e.ask},
          el('summary',{},state[e.status],' · ',e.task),note(date(e.at),' · @',e.from,' · ',e.detail,' ',e.evidence)))),
      team.transfers.length>0 && card(title(tr('任务交接','Transfers')),team.transfers.map(transfer)),
      card(title(tr('托管与连接','Hosting and connection')),note(team.server),
        line(team.owner && button('migrate',tr('迁移托管','Move team'),migrate),
          team.owner && act('migration_status',tr('查看恢复码','Recovery codes'),team.server,[],{},recovery),
          act('migration_recover',tr('恢复连接','Reconnect'),team.name,[code('code',tr('个人恢复码','Personal recovery code'))]),
          !team.owner && act('leave',tr('退出团队','Leave team'),`@${team.name} · ${team.team}`)))]
  }

  function page(posts) {
    return el('section',{class:'impact-page','data-row':posts?'bulletins':'team'},
      el('div',{class:'impact-inner team-inner'},
        el('div',{class:'impact-head'},menu(),el('h1',{},posts?tr('黑板','Blackboard'):tr('团队设置','Team settings')),
          team?.joined && act('sync',tr('立即同步','Sync now'),team.server),
          button('reload-team',tr('刷新','Refresh'),()=>reload(true),{disabled:reading})),
        error ? failure(error) : !team ? note(tr('正在读取…','Loading…')) :
        !team.joined ? (posts?card(note(tr('加入团队后可以在这里看公告和决定。','Join a team to see posts.')),button('open-team',tr('团队设置','Team settings'),()=>select('team'))):setup()) :
        team.waiting ? card(note(tr('正在等待团队确认，请稍后同步。','Waiting for confirmation. Sync again shortly.'))) :
        [warning(),posts?blackboard():settings()]))
  }
  return {reload,page,controls,rows,detail,capture,warning,active:()=>modal.open,joined:()=>team?.joined && !team.waiting}
}
