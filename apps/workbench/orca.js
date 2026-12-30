import {canRunNext} from './model.js'

// A native dialog lives outside the refreshable board. A board refresh must
// never move the recipient or overwrite the person's draft mid-composition.
export function orcaPanel({el,button,tr,invoke,icon}) {
  const modal=el('dialog',{class:'orca','aria-labelledby':'orca-title'})
  document.body.append(modal)
  const drafts=new Map(), receipts=new Map(), sending=new Set()
  let turn=0,timer
  function advance(){
    clearTimeout(timer)
    return ++turn
  }
  modal.addEventListener('close',()=>{if(!modal.open){advance();offered=null;modal.replaceChildren()}})
  const status=(text,cls='')=>el('p',{class:'orca-status '+cls,role:'status'},text)
  const error=code=>({
    missing:tr('找不到 Orca，请先安装 Mac 版 Orca。','Install Orca for Mac first.'),
    stale:tr('任务记录已变化，请刷新后重新打开。','Refresh the changed task first.'),
    changed:tr('会话已变化，请重新选择。','This chat changed. Choose it again.'),
    invalid:tr('请缩短消息，首字符请勿使用短横线。','Shorten the text and avoid starting with a dash.'),
    uncertain:tr('未确认是否送达。请先刷新对话或到 Orca 核对，避免重复发送。','Delivery unknown. Check the conversation before sending again.'),
  })[code]||tr('无法连接本机 Orca。请确认 Orca 正在运行，再刷新。','Check that Orca is running locally, then refresh.')
  const caption=c=>[c.repo,c.workspace,c.agent].filter(Boolean).join(' / ')
  const title=c=>c.title||c.workspace||c.agent
  const current=t=>modal.open&&turn===t
  const actions=task=>[
      [tr('问卡点','Blockers'),tr('请先核实现在还卡在哪里，说明需要我做什么。先不要改动。','Recheck the blocker and tell me what you need from me. Do not make changes yet.')],
      task.queue_action==='observe'
        ? [tr('现在复查','Review now'),tr('只按约定复查到期事项，报告证据和缺口，不要重做或发布。','Perform the scheduled follow-up only. Report evidence and gaps. Do not repeat or publish the original work.')]
        : canRunNext(task) && [tr('继续推进','Continue'),tr('先核实能否继续。条件满足就推进下一步并验证，否则告诉我还缺什么。不要代我审批或发布。','Check prerequisites. If clear, continue and verify the next step. Otherwise report what is missing. Do not approve or publish.')]
    ].filter(Boolean)
  // Redrawing the board must never dispatch a message. Only a click can send.
  const cache=new Map(), notices=new Map()
  let currentBar=null
  function discover(task,force=false){
    const key=JSON.stringify([task.id,task.root])
    const last=cache.get(key)
    if(!force && last && Date.now()-last.at<30000)return last.pending
    const pending=invoke('orca_chats',{id:task.id})
    cache.set(key,{at:Date.now(),pending})
    return pending
  }
  function repaint(){if(currentBar?.isConnected)currentBar.paint()}
  function controls(task){
    const bar=el('div',{class:'agent-bar'})
    currentBar=bar
    let data,problem,version=0
    const info=text=>el('span',{class:'agent-caption',title:text},text)
    const retry=()=>button('orca-detect',tr('重新检测','Retry'),()=>load(true))
    function paint(){
      const same=data?.chats.filter(c=>c.matched)||[]
      const c=same.length===1 && !data.truncated && same[0]
      if(problem)return bar.replaceChildren(info(problem==='missing'?tr('未检测到 Orca CLI','Orca CLI not found'):error(problem)),retry())
      if(!data)return bar.replaceChildren(info(tr('正在检测本机 Orca…','Checking local Orca…')))
      if(!data.chats.length)return bar.replaceChildren(info(tr('Orca 暂无聊天会话','No Orca chats')),retry())
      const view=button('orca-view',c?tr('查看对话','View chat'):tr('选择会话','Choose chat'),()=>open(task),{disabled:!!sending.size})
      if(!c)return bar.replaceChildren(info(data.truncated?tr('Orca 会话列表不完整','Incomplete chat list'):same.length?tr('此目录有多个 Orca 会话','Multiple Orca chats'):tr('此目录没有 Orca 会话','No Orca chat in this workspace')),view,retry())
      const key=JSON.stringify([task.id,c.tree,c.id])
      const receipt=notices.get(key)
      const name=[c.agent||'Orca',title(c)].filter(Boolean).join(' · ')
      const line=el('div',{class:'agent-line'},info(name),view)
      if(task.closed||task.kind==='closed')return bar.replaceChildren(line)
      // A history lookup must never enter the send/draft handlers.
      const progress=button('orca-progress',tr('问进展','Progress'),()=>open(task,true),{
        title:tr('只读已有记录，不发送消息','Read existing activity without sending a message'),
        disabled:!!sending.size
      })
      const buttons=actions(task).map(([label,body],i)=>{
        const text='「'+task.title+'」 '+body
        return button('direct-'+(i+1),label,async()=>{
          if(!bar.isConnected||sending.size||notices.get(key)?.locked)return
          sending.add(key)
          notices.set(key,{text:tr('正在发送…','Sending…')})
          paint()
          try{
            await invoke('orca_send',{id:task.id,session:c.id,tree:c.tree,text,direct:true})
            const sent={text:tr('已发送「'+label+'」，查看对话跟进。','Sent. View chat for updates.'),locked:true}
            notices.set(key,sent)
            receipts.set(key,sent.text)
            setTimeout(()=>{sent.locked=false;repaint()},2000)
          }catch(code){
            notices.set(key,{text:error(code),locked:code==='uncertain',failed:true})
            if(code==='uncertain')receipts.set(key,error(code))
            if(code==='changed'||code==='missing'||code==='unavailable')load(true)
          }finally{sending.delete(key);repaint()}
        },{title:text,disabled:!!sending.size||receipt?.locked})
      })
      bar.replaceChildren(line,el('div',{class:'agent-commands'},progress,buttons),
        el('small',{role:'status',class:receipt?.failed?'bad':''},receipt?.text||tr('问进展只读记录。其余快捷操作会发送消息。','Progress only reads history. Other shortcuts send messages.')))
    }
    async function load(force){
      const n=++version
      data=problem=null
      paint()
      try{
        const result=await discover(task,force)
        if(n===version)data=result
      }catch(e){if(n===version)problem=e||'unavailable'}
      if(n===version)paint()
    }
    bar.paint=paint
    load(false)
    return bar
  }
  function frame(task,...body){
    modal.replaceChildren(
      el('header',{},el('strong',{id:'orca-title'},tr('Orca 对话','Orca chat')),
        button('orca-close',icon('close'),()=>modal.close(),{'aria-label':tr('关闭','Close')})),
      el('div',{class:'orca-task'},task.title),...body.filter(Boolean))
    if(!modal.open)modal.showModal()
  }
  let offered=null
  function draft(task,text){
    if(modal.open)return
    offered={id:task.id,text}
    return open(task)
  }
  async function open(task,progress=false){
    if(modal.open)return
    if(sending.size){
      frame(task,status(tr('另一条消息还在发送，请稍后再试。','Another message is being sent. Try again shortly.')))
      return
    }
    const token=advance()
    frame(task,status(tr('查找本机聊天会话…','Finding local chats…')))
    const retry=button('orca-retry',tr('刷新','Refresh'),()=>{const kept=offered;modal.close();offered=kept;open(task,progress)})
    try{
      const {chats,truncated}=await discover(task,true)
      if(!current(token))return
      const same=chats.filter(c=>c.matched)
      function pick(){
        advance()
        const group=list=>list.map(c=>button('chat-'+c.id,
          [el('strong',{},title(c)),el('small',{},caption(c))],()=>conversation(task,c,pick,progress),{class:'chat-option'}))
        frame(task,el('div',{class:'chats'},
          status(same.length?tr('同一工作目录，请选择会话','Choose a chat in this workspace'):
            tr('没有匹配的聊天。你可以指定其他工作区的会话。','No exact match. Choose another workspace manually.')),
          group(same),
          chats.length>same.length&&el('details',{open:!same.length},el('summary',{},tr('其他工作区','Other workspaces')),group(chats.filter(c=>!c.matched))),
          !chats.length&&status(tr('请在 Orca 中打开聊天。这里不会向终端输入指令。','Open a chat in Orca. Terminal input is not supported.')),
          truncated&&status(tr('仅显示部分会话。','Only some chats are available.')),retry))
      }
      if(same.length===1&&!truncated)conversation(task,same[0],pick,progress)
      else pick()
    }catch(e){if(current(token))frame(task,el('div',{class:'chats'},status(error(e),'bad'),retry))}
  }
  function conversation(task,c,pick,progress=false){
    const token=advance(), key=JSON.stringify([task.id,c.tree,c.id])
    const target={id:task.id,session:c.id,tree:c.tree}
    const thread=el('div',{class:'chat-history','aria-live':'polite'})
    const note=status(receipts.get(key)||tr('仅发送输入框中的文字。可能启动新一轮工作并消耗 Token。','Only the draft is sent. This may start work and use tokens.'))
    const editor=el('textarea',{rows:3,maxlength:3800,placeholder:tr('给 Orca 发消息…','Message Orca…'),'aria-label':tr('消息','Message')})
    editor.value=drafts.get(key)||''
    if(offered?.id===task.id&&!progress){
      const held=editor.value.trim()
      editor.value=(held&&!held.includes(offered.text)?held+'\n\n'+offered.text:held||offered.text).slice(0,3800)
      drafts.set(key,editor.value)
      offered=null
    }
    const sync=el('small',{class:'chat-sync'})
    const activity=el('div',{class:'chat-activity',role:'status'})
    let ready=false,reading=false,previous='',failures=0
    const view=button('progress-chat',tr('查看对话','View chat'),()=>conversation(task,c,pick))
    const refresh=button('orca-refresh',[icon('sync',14),tr('刷新对话','Refresh chat')],()=>read())
    const send=button('orca-send',tr('发送到 Orca','Send to Orca'),submit,{class:'primary'})
    const switcher=button('orca-change',tr('换会话','Switch chat'),pick)
    function update(){
      send.disabled=!ready||sending.has(key)||!editor.value.trim()
      refresh.disabled=reading||sending.has(key)
      switcher.disabled=editor.disabled=sending.has(key)
    }
    function save(){drafts.set(key,editor.value);update()}
    editor.addEventListener('input',save)
    const prefix='「'+task.title+'」'
    const suggestions=actions(task).map(([s,text],i)=>button('draft-'+(i+1),s,()=>{
      if(editor.disabled)return
      const value=(editor.value.trim()?editor.value.trimEnd()+'\n':prefix+' ')+text
      if(value.length>editor.maxLength)return
      editor.value=value;save();editor.focus()
    }))
    frame(task,el('div',{class:'chat-target'},el('div',{},el('strong',{},title(c)),el('small',{},caption(c))),switcher),
      !c.matched&&status(tr('不同工作目录，请核对收件人和消息内容。','Different workspace. Check the recipient and draft.'),'warn'),
      el('div',{class:'chat-tools'},sync,refresh),activity,
      thread,progress?el('footer',{class:'progress-footer'},
        el('small',{},tr('仅读取已有记录，不会唤醒 Agent。','Only reads history. No agent is started.')),view)
        :el('footer',{},el('div',{class:'chat-quick'},suggestions),editor,note,send))
    if(progress)modal.querySelector('#orca-title').textContent=tr('任务进展','Task progress')

    function display(data){
      const entries=data.entries
      const working=data.state==='working'
      const pending=entries.at(-1)?.role==='user'
      const parts=[]
      if(working)parts.push(tr('Agent 正在处理','Agent working'))
      if(pending)parts.push(tr('最近的提问还没有回复','No reply to the latest question yet'))
      if(data.tools)parts.push(tr('近期工具调用 '+data.tools+' 次','Recent tool calls: '+data.tools))
      if(data.running)parts.push(tr(data.running+' 项运行中',data.running+' running'))
      activity.textContent=parts.join(' · ')
      activity.hidden=!parts.length
      const signature=JSON.stringify(entries)
      if(signature===previous)return
      const follow=!previous||thread.scrollHeight-thread.clientHeight-thread.scrollTop<40
      previous=signature
      if(progress){
        const last=entries.findLast(m=>m.role==='assistant')
        const label=pending?tr('上次回复','Previous reply'):tr('最近回复','Latest reply')
        thread.replaceChildren(last?
          el('div',{class:'bubble assistant'},el('small',{},label+' · '+c.agent),el('div',{},last.text)):
          status(tr('最近的记录里没有 Agent 文字回复。','No agent reply in recent history.')))
        thread.scrollTop=0
      }else{
        thread.replaceChildren(...entries.map(m=>el('div',{class:'bubble '+m.role},el('small',{},m.role==='user'?tr('用户','User'):c.agent),el('div',{},m.text))))
        if(!entries.length)thread.append(status(tr('最近没有可显示的文字消息。','No recent text messages.')))
        if(follow)thread.scrollTop=thread.scrollHeight
      }
    }

    // Schedule from completion, never on a fixed interval. A slow CLI cannot
    // pile up overlapping reads or replace the editor while someone is typing.
    let revisit=false
    async function read(){
      if(sending.has(key)||!current(token))return
      if(reading){revisit=true;return}
      clearTimeout(timer)
      reading=true;update()
      if(!previous)sync.textContent=tr('读取中…','Loading…')
      let delay=12000
      try{
        const data=await invoke('orca_read',target)
        if(!current(token)||sending.has(key))return
        display(data)
        failures=0
        ready=true
        if(data.state==='working'||data.entries.at(-1)?.role==='user')delay=5000
        sync.textContent=tr('自动刷新 · ','Auto-refresh · ')+new Date().toTimeString().slice(0,8)
      }catch(e){
        if(!current(token))return
        ready=false
        failures++
        sync.textContent=error(e)
        activity.hidden=true
        if(!previous)thread.replaceChildren()
        delay=['changed','stale','missing'].includes(e)?0:Math.min(60000,5000*2**failures)
      }finally{
        reading=false;update()
        if(current(token)&&!sending.has(key)&&delay){
          timer=setTimeout(read,revisit?0:delay)
          revisit=false
        }
      }
    }
    async function submit(){
      if(!current(token)||send.disabled)return
      const text=editor.value.trim()
      sending.add(key);update();repaint()
      note.textContent=tr('正在发送…','Sending…')
      try{
        await invoke('orca_send',{...target,text})
        drafts.delete(key)
        receipts.set(key,tr('Orca 已接收，回复会自动显示。','Accepted by Orca. Replies will appear here.'))
        editor.value=''
      }catch(e){receipts.set(key,error(e))}
      finally{
        sending.delete(key);notices.delete(key);repaint()
        note.textContent=receipts.get(key);update()
      }
      if(current(token))await read()
    }
    update();read()
  }
  return {open,draft,controls,active:()=>modal.open}
}
