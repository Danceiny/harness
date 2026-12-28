// A native dialog lives outside the refreshable board. A board refresh must
// never move the recipient or overwrite the person's draft mid-composition.
export function orcaPanel({el,button,tr,invoke,icon}) {
  const modal=el('dialog',{class:'orca','aria-labelledby':'orca-title'})
  document.body.append(modal)
  const drafts=new Map(), receipts=new Map(), sending=new Set()
  let turn=0
  modal.addEventListener('close',()=>{if(!modal.open){turn++;modal.replaceChildren()}})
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
  function frame(task,...body){
    modal.replaceChildren(
      el('header',{},el('strong',{id:'orca-title'},tr('联系 Orca','Message Orca')),
        button('orca-close',icon('close'),()=>modal.close(),{'aria-label':tr('关闭','Close')})),
      el('div',{class:'orca-task'},task.title),...body.filter(Boolean))
    if(!modal.open)modal.showModal()
  }
  async function open(task){
    if(modal.open)return
    if(sending.size){
      frame(task,status(tr('另一条消息还在发送，请稍后再试。','Another message is being sent. Try again shortly.')))
      return
    }
    const token=++turn
    frame(task,status(tr('查找本机聊天会话…','Finding local chats…')))
    const retry=button('orca-retry',tr('刷新','Refresh'),()=>{modal.close();open(task)})
    try{
      const {chats,truncated}=await invoke('orca_chats',{id:task.id})
      if(!current(token))return
      const same=chats.filter(c=>c.matched)
      function pick(){
        turn++
        const group=list=>list.map(c=>button('chat-'+c.id,
          [el('strong',{},title(c)),el('small',{},caption(c))],()=>conversation(task,c,pick),{class:'chat-option'}))
        frame(task,el('div',{class:'chats'},
          status(same.length?tr('同一工作目录，请选择会话','Choose a chat in this workspace'):
            tr('没有匹配的聊天。你可以指定其他工作区的会话。','No exact match. Choose another workspace manually.')),
          group(same),
          chats.length>same.length&&el('details',{open:!same.length},el('summary',{},tr('其他工作区','Other workspaces')),group(chats.filter(c=>!c.matched))),
          !chats.length&&status(tr('请在 Orca 中打开聊天。这里不会向终端输入指令。','Open a chat in Orca. Terminal input is not supported.')),
          truncated&&status(tr('仅显示部分会话。','Only some chats are available.')),retry))
      }
      if(same.length===1&&!truncated)conversation(task,same[0],pick)
      else pick()
    }catch(e){if(current(token))frame(task,el('div',{class:'chats'},status(error(e),'bad'),retry))}
  }
  function conversation(task,c,pick){
    const token=++turn, key=JSON.stringify([task.id,c.tree,c.id])
    const target={id:task.id,session:c.id,tree:c.tree}
    const thread=el('div',{class:'chat-history','aria-live':'polite'})
    const note=status(receipts.get(key)||tr('仅发送输入框中的文字。可能启动新一轮工作并消耗 Token。','Only the draft is sent. This may start work and use tokens.'))
    const editor=el('textarea',{rows:3,maxlength:3800,placeholder:tr('给 Orca 发消息…','Message Orca…'),'aria-label':tr('消息','Message')})
    editor.value=drafts.get(key)||''
    let ready=false,reading=false
    const refresh=button('orca-refresh',[icon('sync',14),tr('刷新对话','Refresh chat')],()=>read())
    const send=button('orca-send',tr('发送到 Orca','Send to Orca'),submit,{class:'primary'})
    const switcher=button('orca-change',tr('换会话','Switch chat'),pick)
    function update(){
      send.disabled=!ready||reading||sending.has(key)||!editor.value.trim()
      refresh.disabled=reading||sending.has(key)
      switcher.disabled=editor.disabled=sending.has(key)
    }
    function save(){drafts.set(key,editor.value);update()}
    editor.addEventListener('input',save)
    const prefix='「'+task.title+'」'
    const suggestions=[
      [tr('问进展','Progress'),tr('目前完成了什么？请列出验证结果和下一步。','What is done, verified and next?')],
      [tr('问卡点','Blockers'),tr('请先核实现在还卡在哪里，说明需要我做什么。先不要改动。','Recheck the blocker and tell me what you need from me. Do not make changes yet.')],
      [tr('继续推进','Continue'),tr('先核实能否继续。条件满足就推进下一步并验证，否则告诉我还缺什么。不要代我审批或发布。','Check prerequisites. If clear, continue and verify the next step. Otherwise report what is missing. Do not approve or publish.')]
    ].map(([s,text],i)=>button('draft-'+i,s,()=>{
      if(editor.disabled)return
      const value=(editor.value.trim()?editor.value.trimEnd()+'\n':prefix+' ')+text
      if(value.length>editor.maxLength)return
      editor.value=value;save();editor.focus()
    }))
    frame(task,el('div',{class:'chat-target'},el('div',{},el('strong',{},title(c)),el('small',{},caption(c))),switcher),
      !c.matched&&status(tr('不同工作目录，请核对收件人和消息内容。','Different workspace. Check the recipient and draft.'),'warn'),
      el('div',{class:'chat-tools'},el('small',{},tr('最近消息','Recent messages')),refresh),
      thread,el('footer',{},el('div',{class:'chat-quick'},suggestions),editor,note,send))
    async function read(){
      if(reading||sending.has(key)||!current(token))return
      reading=true;update()
      if(!thread.childNodes.length)thread.append(status(tr('正在读取…','Loading…')))
      try{
        const data=await invoke('orca_read',target)
        if(!current(token))return
        thread.replaceChildren(...data.entries.map(m=>el('div',{class:'bubble '+m.role},el('small',{},m.role==='user'?tr('用户','User'):c.agent),el('div',{},m.text))))
        if(!data.entries.length)thread.append(status(tr('最近没有可显示的文字消息。','No recent text messages.')))
        if(data.state==='working')thread.append(status(tr('Agent 正在处理…','Agent working…')))
        thread.scrollTop=thread.scrollHeight
        ready=true
      }catch(e){ready=false;thread.replaceChildren(status(error(e),'bad'))}
      finally{reading=false;update()}
    }
    async function submit(){
      if(!current(token)||send.disabled)return
      const text=editor.value.trim()
      sending.add(key);update()
      note.textContent=tr('正在发送…','Sending…')
      try{
        await invoke('orca_send',{...target,text})
        drafts.delete(key)
        receipts.set(key,tr('Orca 已接收。刷新对话查看后续回复。','Accepted by Orca. Refresh to check for a reply.'))
        editor.value=''
      }catch(e){receipts.set(key,error(e))}
      finally{
        sending.delete(key)
        note.textContent=receipts.get(key);update()
      }
      if(!editor.value&&current(token))await read()
    }
    update();read()
  }
  return {open,active:()=>modal.open}
}
