// Run from the repository root with Playwright. An opaque-origin frame has
// neither localStorage nor alert/confirm nor permission to submit forms.
import { createRequire } from 'node:module'
import assert from 'node:assert/strict'
import { mkdirSync } from 'node:fs'
const { chromium } = createRequire(import.meta.url)('playwright')
const dir = process.argv[2]
if (dir) mkdirSync(dir,{recursive:true})
const browser = await chromium.launch({ executablePath:process.env.CHROMIUM_PATH })
try {
  const page=await browser.newPage({viewport:{width:320,height:640},locale:'en-US'})
  const errors=[]
  page.setDefaultTimeout(30000)
  page.on('pageerror',e=>{ errors.push(e.message); console.error(e.stack) })
  page.on('console',m=>{ if (m.type()==='error') { errors.push(m.text()); console.error(m.text()) } })
  await page.route('http://desk.test/**',route=>{
    const path=new URL(route.request().url()).pathname
    if (path==='/') return route.fulfill({contentType:'text/html',body:
      '<style>body{margin:0}iframe{display:block;width:100vw;height:100vh;border:none}</style><iframe sandbox="allow-scripts" src="orca-panel.html"></iframe>'})
    if (!/^\/[a-z0-9.-]+\.(html|js|css|svg)$/.test(path)) return route.abort()
    return route.fulfill({path:process.cwd()+'/apps/workbench'+path,headers:{'access-control-allow-origin':'*'}})
  })
  await page.addInitScript(()=>{
    if (window.top===window) return
    const team={enabled:true,joined:true,owner:true,team:'test',name:'test',label:'Team',server:'localhost',
      members:[{name:'test',owner:true}],pending:[],announcements:[],transfers:[],progress:{items:[]},
      wake:{enabled:true,paused:[],events:[],used:0,daily_limit:5}}
    const board={engineer:{name:'Test',id:'test'},requests:[],asks:[],channels:['desktop'],open:[],closed:[]}
    const scenario=window.scenario={context:null,problem:'missing',calls:[],prefs:{},connected:false}
    scenario.board = board
    const schedule = window.setInterval
    window.setInterval = (fn,ms,...args) => {
      if (ms===30000) { scenario.poll=fn; return 1 }
      return schedule(fn,ms,...args)
    }
    let push
    window.orca={
      locale:'zh-CN',
      on(event,fn) { if(event==='workspace.changed') scenario.switch=fn },
      host:{async call(name,{key,value}={}) {
        if(name==='workspace.readContext') return scenario.context
        if(name==='storage.keys') return {keys:Object.keys(scenario.prefs)}
        if(name==='storage.get') return {value:scenario.prefs[key]}
        if(name==='storage.set') { scenario.prefs[key]=value; return {ok:true} }
        throw Error(name)
      }},
      plugin:{
        on(event,fn) { if(event==='harness.panel') push=fn },
        async request(name,{token,workspaceId,command,args}) {
          if(workspaceId!=='test-workspace') throw Error('wrong workspace')
          if(name==='harness.connect') {
            push({token:'test-session'})
            scenario.connected=true
            return {ok:true}
          }
          if(name!=='harness.workbench'||token!=='test-session') throw Error('wrong session')
          // Orca validates the input as JSON before sending it to the worker.
          // structuredClone preserves undefined, but it is not a JSON value.
          JSON.stringify(args, (key, value) => {
            if (value === undefined) throw Error('input: Invalid input')
            return value
          })
          const {input,id}=args
          scenario.calls.push(input?.action||command)
          if(scenario.problem) return {ok:false,error:{kind:scenario.problem,text:'Runtime unavailable'}}
          const result=value=>({ok:true,value:structuredClone(value)})
          if(command==='board') {
            scenario.shown=true
            return result({board:{...board,at:new Date().toISOString()}})
          }
          if(command==='orca_chats') return result({chats:[]})
          if(command==='evidence') {
            if(args.root!=='/test' || !/^E-20260101-[ab]{6}$/.test(id)) throw Error('bad evidence request')
            return result({evidence:{command:'check',duration_s:2,started:'2026-01-01T00:00:00Z',exit_code:0},
              output:id,output_complete:true,integrity:{state:'verified'}})
          }
          if(command==='handoff') return result({task:id,path:'/test/HANDOFF.md',text:'Receipt',checkpoints:[],
            compact:{next:'Verify the new panel',checkpoint:'Receipt',open:[]},
            acceptance:{tree:'changed',items:scenario.items||[],accept:{branch:'test-branch',revision:'test-revision'}}})
          if(command==='accept' && args.step.action==='check') return result({ok:false,text:''})
          if(command==='team') switch(input.action) {
            case 'snapshot':return result(team)
            case 'claim_list':return result({claims:[]})
            case 'compact':return result({task:input.task,path:'/test/HANDOFF.md',brief:'Private brief'})
            case 'capture':
              if(!input.confirmed) throw Error('no explicit submit')
              if(!scenario.shown) throw Error('Refresh the board first.')
              scenario.shown=false
              if(input.project.includes('\t')) throw Error('harness: Use one line within the field limit.')
              await new Promise(resolve=>{scenario.release=resolve})
              board.open.push({id:'T-test',title:input.title,state:'active',root:'/test',branch:'main',
                priority:'P1',created:'2026-12-29T00:00:00Z',attention:{project:input.project,personal:true},
                acceptance:{tree:'deferred',items:[]}})
              return result({task:'T-test'})
          }
          throw Error('unexpected request '+command)
        },
      },
    }
  })
  await page.goto('http://desk.test/')
  const frame=page.frames()[1]
  const key=k=>frame.locator('[data-key="'+k+'"]')
  const click=k=>key(k).click()
  const snap=async name=> {
    const clipped=await frame.evaluate(()=>[...document.querySelectorAll('#view,.queue,.qhead,.feed,.paper,.impact-page,dialog[open]')]
      .filter(el=>el.scrollWidth>el.clientWidth+1).map(el=>[el.className,el.clientWidth,el.scrollWidth]))
    if (dir) await page.screenshot({path:dir+'/'+name+'.png'})
    assert.deepEqual(clipped,[],name+' overflows '+JSON.stringify(clipped))
  }
  await frame.getByText('请先在 Orca 中打开工作区',{exact:false}).waitFor()
  assert.equal(await frame.evaluate(()=>scenario.connected),false)
  await frame.evaluate(()=>{ scenario.context={workspaceId:'test-workspace'} })
  await click('refresh')
  await frame.getByText('先安装 Harness CLI').waitFor()
  await frame.getByText('安装后刷新').waitFor()
  await frame.getByText(/Harness Tools.*Install workbench CLI/).waitFor()
  assert.doesNotMatch(await frame.locator('body').innerText(), /Harness Desktop|\.dmg|Harness[.]app/)
  assert.equal(await key('example').count(),0)
  await snap('missing')
  await frame.evaluate(()=>{ scenario.problem='old' })
  await click('refresh')
  await frame.getByText('请更新 Harness CLI').waitFor()
  await frame.getByText('更新后刷新').waitFor()
  await frame.evaluate(()=>{ scenario.problem=null })
  await click('refresh')
  await key('capture').waitFor()
  await snap('empty')
  await click('capture')
  await click('submit-form')
  assert.equal(await frame.evaluate(()=>scenario.calls.includes('capture')),false)
  await key('field-title').fill('Inspect the panel')
  await key('field-project').fill('Harness\tOrca')
  await click('submit-form')
  await key('submit-form').filter({hasText:'重试'}).waitFor()
  await frame.getByText(/项目.*制表符/).waitFor()
  assert.equal(await key('field-title').inputValue(),'Inspect the panel')
  assert.equal(await key('field-project').inputValue(),'Harness\tOrca')
  assert.equal(await frame.evaluate(()=>scenario.board.open.length),0)
  assert.equal(await frame.evaluate(()=>scenario.shown),true)
  await key('field-project').fill('Harness / Orca')
  await snap('capture')
  // Hold the worker until the UI visibly acknowledges the click.
  const feedback = await frame.evaluate(()=>{
    const submit=document.querySelector('[data-key="submit-form"]')
    const start=performance.now()
    submit.click()
    submit.click()
    return {disabled:submit.disabled,text:submit.textContent,ms:performance.now()-start}
  })
  assert.equal(feedback.disabled,true)
  assert.match(feedback.text,/正在提交/)
  console.log('Submit feedback in the click handler (ms)',feedback.ms)
  await frame.waitForFunction(()=>!!scenario.release)
  await frame.evaluate(()=>scenario.release())
  await frame.getByText(/还没有验收项|Invalid input/).first().waitFor()
  assert.doesNotMatch(await frame.locator('body').innerText(), /Invalid input/)
  assert.match(await frame.locator('.qhead').textContent(),/工作台/)
  await click('tab-notes')
  await key('handoff').waitFor()
  assert.match(await key('handoff').textContent(), /Receipt/)
  await click('tab-checks')
  await key('compact').waitFor()
  await click('why-evidence')
  assert.equal(await key('why-evidence').getAttribute('aria-pressed'),'true')
  await snap('detail')
  await click('compact')
  assert.match(await key('output').inputValue(),/T-test/)
  await click('close-text')
  await click('accept-check')
  await click('branch-cancel')
  assert.equal(await frame.evaluate(()=>scenario.calls.includes('accept')),false)
  await click('accept-check')
  await frame.evaluate(()=>{
    const check=(id,source,status='pass',evidence='')=>({id,source,status,text:'Verify '+id,evidence})
    scenario.items=[
      check('D1','task','pass','E-20260101-aaaaaa：path/a and E-20260101-bbbbbb (path/b)'),
      ...[2,3,4].map(i=>check('D'+i,'task')),
      check('project','project','fail'),
      ...Array.from({length:12},(_,i)=>check('untouched@sub'+i,'generic')),
      ...Array.from({length:4},(_,i)=>check('verify@'+(i?'dir'+i:''),'generic',i?'pass':'fail')),
      ...Array.from({length:19},(_,i)=>check('general'+i,'generic'))
    ]
  })
  await click('branch-continue')
  await key('run-D1').waitFor()
  assert.equal(await frame.locator('.ratio progress').getAttribute('max'),'4')
  assert.equal(await key('standard').evaluate(n=>n.open),false)
  assert.match(await key('standard').locator('summary').first().textContent(),/2 项未通过/)
  await click('run-D1')
  await frame.locator('.run strong').first().filter({hasText:'当时运行成功'}).waitFor()
  assert.match(await frame.locator('.run').first().innerText(),/当前版本重新核对/)
  assert.equal(await frame.locator('.run pre').first().isVisible(),false)
  await frame.locator('.run summary').first().click()
  await frame.locator('.run pre').getByText('E-20260101-aaaaaa').waitFor()
  assert.equal(await frame.evaluate(()=>scenario.calls.filter(c=>c==='evidence').length),2)
  await frame.locator('.run strong').nth(1).waitFor()
  await frame.locator('.run summary').nth(1).click()
  await frame.locator('.run pre').getByText('E-20260101-bbbbbb').waitFor()
  const stable=await frame.evaluate(async()=>{
    const panel=document.querySelector('.paper')
    const count=()=>scenario.calls.filter(c=>c==='handoff').length
    const before=count()
    const top=panel.scrollTop
    scenario.poll()
    await new Promise(r=>setTimeout(r,100))
    const row=document.querySelector('.items .item')
    const log=row.querySelector('.run')
    return {samePanel:panel.isConnected,handOffs:count()-before,
      scroll:panel.scrollTop-top,layout:getComputedStyle(row).display,
      below:log.getBoundingClientRect().top>=row.querySelector('.itemactions').getBoundingClientRect().bottom}
  })
  assert.deepEqual(stable,{samePanel:true,handOffs:0,scroll:0,layout:'grid',below:true})
  await snap('expanded-evidence')
  // A different task really did change. The user's scroll position and
  // the two open logs must survive that update as well.
  const beforeUpdate = await frame.locator('.paper').evaluate(n=>n.scrollTop)
  await frame.evaluate(()=>{
    scenario.board.open.push({...scenario.board.open[0],id:'T-second',title:'Other item'})
    scenario.poll()
  })
  await key('row-open:T-second').waitFor({state:'attached'})
  assert.equal(await frame.locator('.paper').evaluate(n=>n.scrollTop),beforeUpdate)
  assert.equal(await frame.locator('.run pre').count(),2)
  await key('standard').locator('summary').first().click()
  await key('repos-untouched').locator('summary').click()
  assert.equal(await key('repos-untouched').locator('.item').count(),12)
  assert.match(await key('repos-verify').textContent(),/主仓库/)
  await snap('grouped-checks')
  await key('compact').waitFor()
  await click('back')
  await click('menu')
  await click('nav-all')
  await snap('progress')
  await frame.locator('.project-brief').click()
  await key('project-questions').locator('summary').click()
  await click('why-delivery')
  await click('enter-initiative')
  await frame.locator('.project-brief').click()
  await click('enter-initiative')
  await key('row-open:T-test').waitFor()
  await frame.evaluate(() => {
    const task = scenario.board.open[0]
    Object.assign(task, {state:'blocked', blocked:{need:'Response'}, next_action:'waiting'})
  })
  await click('menu')
  await click('nav-all')
  await key('progress-view').selectOption('blocked')
  await click('refresh')
  await key('row-blocked:T-test').getByText('等待回复').waitFor()
  await click('row-blocked:T-test')
  await frame.locator('.tag.blocked').filter({hasText:'等待回复'}).waitFor()
  await click('back')
  await click('menu')
  await click('language')
  await click('nav-team')
  await key('invite').waitFor()
  await snap('team')
  await click('menu')
  await click('nav-bulletins')
  await click('announce')
  await key('field-title').fill('Draft only')
  await snap('blackboard')
  const {calls,prefs}=await frame.evaluate(()=>({calls:scenario.calls,prefs:scenario.prefs}))
  assert.equal(calls.filter(action=>action==='capture').length,2)
  assert.equal(await frame.evaluate(()=>scenario.board.open.filter(t=>t.id==='T-test').length),1)
  assert.equal(calls.filter(action=>action==='compact').length,1)
  assert.equal(calls.filter(action=>action==='accept').length,1)
  assert.equal(calls.includes('announce'),false)
  assert.equal(prefs['desk.lang'],'en')
  assert.match(JSON.stringify(prefs),/delivery/)
  assert.doesNotMatch(JSON.stringify(prefs),/Inspect the panel|Harness|Harness|Draft only|T-test|Private brief|test-session/)
  await frame.evaluate(()=>{ scenario.switch({context:{workspaceId:'other'}}) })
  await key('reload-panel').waitFor()
  assert.equal(await frame.locator('dialog[open]').count(),0)
  assert.equal(await key('capture').count(),0)
  await snap('switched')
  await click('reload-panel')
  await frame.getByText('请先在 Orca 中打开工作区',{exact:false}).waitFor()
  assert.deepEqual(errors,[])
  console.log('PASS isolated Orca frame with a fixture worker, 320px, no DOM storage')
} finally { await browser.close() }
