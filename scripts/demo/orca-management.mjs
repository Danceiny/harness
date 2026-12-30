// Automated wiring check. Do not count this run as a human timed trial.
import {createRequire} from 'node:module'
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import {mkdirSync} from 'node:fs'
import assert from 'node:assert/strict'
const {chromium}=createRequire(import.meta.url)('playwright')
const dir=process.argv[2]
if(dir)mkdirSync(dir,{recursive:true})
const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH})
const server=spawn(process.execPath,['orca/management-trial.mjs'],{stdio:['ignore','pipe','inherit']})
try{
  const url=String((await once(server.stdout,'data'))[0]).trim()
  for(const width of [1080,320]){
    const page=await browser.newPage({viewport:{width,height:800},locale:'zh-CN'})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    await page.goto(url)
    await page.click('#start')
    await page.locator('.manager-card').nth(1).waitFor()
    const titles=await page.locator('.manager-card h3').allTextContents()
    assert.deepEqual(titles,['今晚的上线是否延期？','明天先做哪一项？'])
    await page.waitForTimeout(1250)
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
    if(dir)await page.screenshot({path:dir+'/home-'+width+'.png'})
    await page.locator('[data-key^="choose-"]').first().click()
    await page.waitForFunction(()=>document.querySelectorAll('.manager-card').length===1)
    await page.click('[data-key="history"] summary')
    await page.getByText('推迟到明早',{exact:false}).last().waitFor()
    await page.click('#finish')
    await page.fill('#trial textarea',titles.join('\n'))
    await page.click('#trial button')
    assert.equal(JSON.parse(await page.innerText('#trial pre')).passed,true)
    assert.deepEqual(errors,[])
    console.log('Automated sample at',width,'px: two choices, one receipt and correct scoring')
    await page.close()
  }
}finally{
  server.kill()
  await browser.close()
}
