// Exercise the actual Desktop UI against a deterministic multi-project fixture.
// Run with Node and Playwright from the repo root. No service or personal home is used.
import {createRequire} from 'node:module'
import assert from 'node:assert/strict'
import {mkdirSync} from 'node:fs'
const {chromium}=createRequire(import.meta.url)('playwright')
const dir=process.argv[2]
if (dir) mkdirSync(dir,{recursive:true})
const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH})
try {
  const p=await browser.newPage({viewport:{width:1260,height:820},locale:'zh-CN'})
  p.setDefaultTimeout(60000)
  const errors=[]
  p.on('pageerror',e=>{errors.push(e.message);console.error(e.stack)})
  p.on('console',m=>{if (m.type()==='error') console.error(m.text())})
  await p.route('http://desk.test/**',r=>r.fulfill({path:process.cwd()+'/apps/workbench/'+new URL(r.request().url()).pathname.slice(1)}))
  await p.addInitScript(()=>{
    const base={state:'active',priority:'P1',created:'2026-12-28T10:00:00Z',root:'/work/store',branch:'main',acceptance:{tree:'deferred',items:[]}}
    const outcome='建设供应商能力 / 美团接入'
    const task=(id,title,details={})=>({...base,id,title,attention:{project:outcome},...details})
    const open=[
      task('T-launch','决定是否开放首批试单',{goal:'首批酒店可稳定下单、取消和对账',attention:{project:outcome,commitment:'2027-01-01T09:00:00Z',conclusion:'技术联调已通过，试单仍需确认结算条款。'}}),
      task('T-deal','确认结算与退款条款',{attention:{project:outcome,commitment:'2026-12-30T09:00:00Z',personal:true},blocked:{need:'结算周期等美团商务确认',reason:'合同缺少补充条款'},state:'blocked'}),
      task('T-api','核对退款重试是否会重复扣款',{attention:{project:outcome,commitment:'2026-12-31T09:00:00Z',conclusion:'重复退款测试通过，等待对账。'}}),
      task('T-fork','重新跑 24 个测试',{parent:'T-api',attention:null,lineage_kind:'fork'})]
    const dashboard={engineer:{name:'林晓',id:'lin'},requests:[],asks:[],channels:['desktop'],open,closed:[]}
    const team={enabled:true,joined:true,owner:true,team:'team1',name:'lin',label:'供应平台',server:'127.0.0.1:47394',members:[{name:'lin',owner:true},{name:'jia'}],pending:[],announcements:[],transfers:[],progress:{items:[]},wake:{enabled:true,paused:[],events:[],used:1,daily_limit:5}}
    let claims=[]
    window.__TAURI__={event:{listen:async()=>{}},core:{invoke:async(command,{input,id}={})=>{
      if(command==='board')return {board:structuredClone({...dashboard,at:new Date().toISOString()})}
      if(command==='handoff')return {task:id,path:'/tmp/'+id+'/HANDOFF.md',text:'handoff',compact:{next:id==='T-api'?'导入试单账单进行对账':'核对条款',checkpoint:id==='T-api'?'联调通过':'核对过结算币种',open:[{id:'D1',text:id==='T-api'?'复核退款金额':'复核合同'}]},acceptance:{tree:'unknown',items:[]}}
      if(command!=='team')return null
      switch(input.action){
        case 'snapshot':return structuredClone(team)
        case 'claim_list':return {claims:structuredClone(claims)}
        case 'compact':return {task:input.task,path:'/tmp/'+input.task+'/HANDOFF.md',brief:'Auth: test'}
        case 'capture':open.push(task('T-new',input.title,{attention:{project:input.project,personal:true}}));return {task:'T-new'}
        case 'claim_publish':claims.push({...input,status:'open',version:1,author:'lin',id:'C1'});return {}
        case 'announce':team.announcements.push({...input,from:'lin',id:'A1',expires:Date.now()/1000+86400});return {}
        default:throw Error(input.action)
      }
    }}}
  })
  const snap=async name=>dir && p.screenshot({path:dir+'/'+name+'.png'})
  const key=k=>p.locator(`[data-key="${k}"]`)
  const click=k=>key(k).click()
  await p.goto('http://desk.test/index.html',{timeout:90000})
  await key('row-blocked:T-deal').waitFor()
  await key('compact').waitFor()
  await snap('desk')
  await click('nav-all')
  await key('enter-initiative').waitFor()
  await snap('overview')
  assert.equal(await p.locator('.queue .task-filter, .queue .feed h3, .sheet .tag').count(),0)
  assert.equal(await key('why-evidence').isVisible(),false)
  assert.equal(await p.locator('.project-brief').count(),1)
  const view=key('progress-view')
  for (const category of ['mine','involved','claim','blocked','asks','closed','raw','all']) {
    await view.selectOption(category)
    assert.equal(await view.inputValue(),category)
    if(category==='blocked') assert.equal(await p.locator('.checkrow').count(),1)
    if(category==='raw') await key('row-open:T-fork').waitFor()
  }
  await key('project-questions').locator('summary').click()
  assert.equal(await key('why-evidence').getAttribute('aria-pressed'),'false')
  await click('why-evidence')
  await key('proof-open:T-fork').waitFor()
  await click('why-evidence')
  await click('enter-initiative')
  await click('enter-initiative')
  await click('row-open:T-api')
  await key('compact').waitFor()
  await snap('detail')
  await click('why-evidence')
  await click('nav-all')
  await key('proof-open:T-fork').waitFor()
  assert.equal(await key('why-evidence').getAttribute('aria-pressed'),'true')
  await snap('adaptive')
  await click('proof-open:T-api')
  await key('compact').waitFor()
  await click('compact')
  await key('output').waitFor()
  assert((await key('output').inputValue()).includes('T-api'))
  await click('close-text')
  await click('nav-waiting')
  await click('capture')
  await key('field-title').fill('梳理第二批酒店名单')
  await click('submit-form')
  await key('row-open:T-new').waitFor()
  assert.match(await p.locator('.qhead').textContent(),/工作台/)
  await click('claim_publish')
  await click('submit-form')
  await p.locator('.team-section h2').filter({hasText:'开放认领'}).waitFor()
  await click('nav-bulletins')
  await click('announce')
  await key('field-title').fill('首批试单范围')
  await key('field-text').fill('先试三家酒店')
  await click('submit-form')
  await click('submit-form')
  await p.getByText('先试三家酒店',{exact:true}).waitFor()
  await click('nav-team')
  await key('invite').waitFor()
  await snap('settings')
  await p.setViewportSize({width:680,height:800})
  await click('menu')
  await click('nav-waiting')
  await key('row-blocked:T-deal').waitFor()
  assert.equal(await p.getByText('消息',{exact:true}).count(),0)
  await snap('narrow')
  assert.deepEqual(errors,[])
  console.log('PASS Browser integration with fixture bridge')
} finally { await browser.close() }
