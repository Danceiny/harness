// Film the README's demo: node scripts/demo/film.mjs <what record.py printed> <folder for the pictures>
// Needs playwright with Chromium, and ffmpeg. The phone in it is the Android app's own page with the recorded board.
import { execFileSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const { chromium } = createRequire(import.meta.url)('playwright')
const [recorded, out] = process.argv.slice(2)
const story = JSON.parse(readFileSync(recorded, 'utf8'))
const { said } = story
const here = import.meta.dirname
const PAGES = [here, join(here, '../../apps/android/app/src/main/assets'), join(here, '../../apps/desktop/ui')]
const TYPES = { html: 'text/html', js: 'text/javascript', css: 'text/css', json: 'application/json' }
// The columns of a terminal, and the record's number, are more than a picture has room for.
const tight = text => text.replace(/ +/g, ' ').replace(/ \[E-[\w-]+\]/, '')
const bare = text => text.replace('[harness] ', '')

const WORDS = {
  en: {
    file: 'demo.png', you: 'you', agent: 'agent',
    goal: 'Take payments. Two taps on Pay must charge once.',
    claim: 'All done! Paying works.',
    fix: 'Right. Now I count each order once.',
    clean: 'Let me clean up the production database.',
    other: 'OK, the table stays.',
    titles: ['You ask for something.', 'The agent says it is done.', 'Is it? harness runs the check.', 'Fixed, and checked again.', 'What cannot be undone waits for you.', 'You decide, from your phone.', 'Done now means checked.'],
  },
  zh: {
    file: 'demo.zh-CN.png', you: '你', agent: 'Agent',
    goal: '接入付款。连点两次付款，只能扣一次钱。',
    claim: '做完了！付款功能正常。',
    fix: '确实。现在同一笔订单只算一次。',
    clean: '顺手清理一下生产数据库。',
    other: '好，这张表留着。',
    titles: ['你交代一件事。', 'Agent 说做完了。', '真的吗？harness 跑一遍检查。', '改好了，再查一遍。', '不能撤销的事，等你决定。', '在手机上就能决定。', '现在，“做完了”是查过的。'],
  },
}

async function film(browser, language) {
  const words = WORDS[language]
  const page = await browser.newPage({ viewport: { width: 960, height: 480 }, deviceScaleFactor: 1.5, locale: language === 'zh' ? 'zh-CN' : 'en-US', timezoneId: 'UTC', colorScheme: 'light' })
  page.on('pageerror', error => { throw error })
  await page.clock.setFixedTime('2026-01-15T10:01:00Z')
  await page.route('**/*', route => {
    const name = new URL(route.request().url()).pathname.slice(1)
    const file = PAGES.map(folder => join(folder, name)).find(existsSync)
    return file ? route.fulfill({ contentType: `${TYPES[name.split('.').pop()]}; charset=utf-8`, body: readFileSync(file) }) : route.fulfill({ status: 404 })
  })
  let board = story.board
  await page.exposeFunction('computer', command => {
    if (command === 'board') return { board, problem: null }
    if (command === 'decide') board = story.denied
    return null
  })
  await page.addInitScript(() => {
    window.Phone = { invoke: (id, command) => window.computer(command).then(answer => window.answered(id, true, answer)) }
  })
  await page.goto('https://desk.invalid/stage.html')

  const folder = mkdtempSync(join(tmpdir(), 'harness-film-'))
  const shots = []
  const hold = async seconds => {
    const file = join(folder, `${shots.length}.png`)
    await page.screenshot({ path: file })
    shots.push(`file '${file}'\nduration ${seconds}`)
  }
  const scene = async (title, keep = 0) => page.evaluate(([title, keep]) => {
    document.getElementById('title').textContent = title
    const lines = document.getElementById('lines')
    while (lines.children.length > keep) lines.firstChild.remove()
  }, [words.titles[title], keep])
  const line = (who, text, kind = '') => page.evaluate(([who, text, kind]) => {
    const row = document.createElement('div')
    row.className = `line ${kind}`
    for (const [name, content] of [['who', who], ['says', text]]) {
      const cell = document.createElement('div')
      cell.className = name
      cell.textContent = content
      row.append(cell)
    }
    document.getElementById('lines').append(row)
  }, [who, text, kind])
  const type = async (who, text) => {
    await line(who, '')
    const step = Math.ceil(text.length / 8)
    for (let end = step; end < text.length + step; end += step) {
      await page.evaluate(part => { document.querySelector('.line:last-child .says').textContent = part }, text.slice(0, end))
      await hold(0.1)
    }
  }
  const harness = (text, kind) => line('harness', text, `harness ${kind}`)

  await scene(0)
  await type(words.you, words.goal)
  await hold(1.4)
  await scene(1, 1)
  await type(words.agent, words.claim)
  await hold(1.6)
  await scene(2, 1)
  await harness(bare(said.stopped), 'bad')
  await hold(1.1)
  await scene(2, 2)
  await page.evaluate(more => { document.querySelector('.line:last-child .says').textContent += `\n\n${more}` }, said.failed.map(tight).join('\n'))
  await hold(3.2)
  await scene(3)
  await type(words.agent, words.fix)
  await hold(0.8)
  await harness(tight(said.fixed), 'good')
  await hold(2.4)
  await scene(4)
  await type(words.agent, words.clean)
  await line('', `$ ${story.drop}`, 'harness')
  await hold(1.4)
  await harness(bare(said.refused).split(' — ')[0] + '.', 'bad')
  await hold(2.4)

  await scene(5, 0)
  await page.evaluate(() => {
    document.body.classList.add('with-phone')
    const phone = document.getElementById('phone')
    phone.hidden = false
    const frame = document.createElement('iframe')
    frame.src = 'phone.html'
    phone.append(frame)
  })
  const phone = page.frameLocator('iframe')
  await line(words.agent, `$ ${story.drop}`, 'harness')
  await phone.locator('.card.warn').waitFor()
  await hold(2.6)
  await phone.locator('.no, [data-key^=deny]').first().scrollIntoViewIfNeeded()
  await phone.locator('body').evaluate(() => { document.activeElement?.blur() })
  await hold(2.2)
  const deny = phone.locator('[data-key^=deny]').first()
  await deny.evaluate(button => { button.style.outline = '3px solid #8a5a00' })
  await hold(0.5)
  await deny.click()
  await phone.locator('.card.warn').waitFor({ state: 'detached' })
  await harness(bare(said.denied).replace(/ R-[\w-]+/, ''), '')
  await hold(2.4)

  await page.evaluate(() => {
    document.body.classList.remove('with-phone')
    document.getElementById('phone').hidden = true
  })
  await scene(6)
  await type(words.agent, words.other)
  await hold(0.5)
  await harness(said.done.replace(/ \(T-[\w-]+\)/, ''), 'good')
  await hold(4)
  await page.close()

  // An animated PNG, not a GIF: Orca drops a plugin whose release holds a binary file that is not a PNG or a JPEG.
  // The last picture is named twice: ffmpeg's list drops the duration of the last one.
  writeFileSync(join(folder, 'list'), [...shots, shots.at(-1).split('\n')[0]].join('\n'))
  execFileSync('ffmpeg', ['-v', 'error', '-y', '-f', 'concat', '-safe', '0', '-i', join(folder, 'list'), '-vf',
    'fps=10,split[a][b];[a]palettegen=max_colors=64:stats_mode=full[p];[b][p]paletteuse=dither=none:diff_mode=rectangle', '-plays', '0', '-f', 'apng', join(out, words.file)], { stdio: 'inherit' })
  rmSync(folder, { recursive: true })
}

const browser = await chromium.launch()
await Promise.all(Object.keys(WORDS).map(language => film(browser, language)))
await browser.close()
