// Accepting a task from its checklist. Every step is one of harness's own commands, and harness decides
// whether it holds. Forms live in a dialog outside the board, so a refresh never takes a draft away.
import { closable, itemActions, openList, otherBranch, summaryFits, verdict } from './model.js'

export function acceptPanel({ el, button, tr, icon, invoke, draw, say, wrong, context, settled, review, refresh }) {
  const modal = el('dialog', { class: 'accept', 'aria-labelledby': 'accept-title' })
  document.body.append(modal)
  const drafts = new Map(), outcomes = new Map(), branches = new Set()
  let running = null

  const usable = task => {
    const { demo } = context()
    return !task.closed && (demo || Boolean(task.acceptance.accept))
  }
  const allowed = () => {
    const { demo, board } = context()
    return demo || Boolean(board?.channels?.includes('desktop'))
  }
  const locked = task => {
    const { demo, stale } = context()
    return Boolean(running) || (!demo && (stale || task.rereading || task.refreshFailed || !task.acceptance.accept?.revision))
  }

  // Sandboxed panels cannot use window.confirm. Escape or a workspace switch
  // must cancel the choice, just like dismissing the native prompt.
  function confirmBranch(question) {
    if (!document.documentElement.hasAttribute('data-orca')) return confirm(question)
    const dialog = el('dialog', { class:'accept', 'aria-label':tr('核对分支','Check branch') },
      el('p', {}, question),
      el('footer', {},
        button('branch-cancel', tr('取消','Cancel'), () => dialog.close()),
        button('branch-continue', tr('继续','Continue'), () => dialog.close('continue'), { class:'primary' })))
    document.body.append(dialog)
    return new Promise(resolve => {
      dialog.addEventListener('close', () => {
        dialog.remove()
        resolve(dialog.returnValue === 'continue')
      }, { once:true })
      dialog.showModal()
    })
  }

  async function perform(task, action, extra = {}) {
    const { demo, pretend, stale, staleText } = context()
    if (demo) { say(pretend); return true }
    if (stale) { say(staleText); return false }
    if (running) return false
    const branch = otherBranch(task)
    const seen = JSON.stringify([task.id, branch])
    if (branch && !branches.has(seen)) {
      if (!await confirmBranch(tr(`当前分支是 ${branch}，任务记录的分支是 ${task.branch}。仍要在当前分支上继续吗？`,
        `This folder is on ${branch}, and the task was recorded on ${task.branch}. Continue on ${branch}?`))) return false
      branches.add(seen)
    }
    if (running || context().stale) return false
    running = { id: task.id, action }
    outcomes.delete(task.id)
    draw()
    let ok = false
    try {
      const result = await invoke('accept', { step: { id: task.id, revision: task.acceptance.accept.revision, action, ...extra } })
      ok = result.ok
      running.saved = ok
      draw()
      if (!ok && result.text) outcomes.set(task.id, { text: result.text, bad: true })
      else say({
        attest: tr('已确认通过', 'Confirmed'),
        waive: tr('已豁免', 'Waived'),
        checkpoint: tr('已补写交接记录', 'Handoff updated'),
        check: ok ? tr('全部检查通过', 'Every check passed') : tr('检查完成，仍有未通过项', 'Checked. Some items are still open.'),
        done: tr('任务已验收并关闭', 'Task accepted and closed'),
      }[action], ok ? 'success' : 'info')
    } catch (error) {
      outcomes.set(task.id, { text: wrong(error), bad: true })
    }
    try {
      await settled(task.id, action === 'done' && ok)
    } finally {
      running = null
      draw()
    }
    return ok
  }

  function form(task, { kind, item, title, hint, about, label, fallback = '', optional = false, fits, submit, action }) {
    if (modal.open) return
    const key = JSON.stringify([task.id, kind, item?.id ?? ''])
    const field = el('textarea', { rows: 3, maxlength: kind === 'done' ? 200 : 600, placeholder: label, 'aria-label': label })
    field.value = drafts.get(key) ?? ''
    const value = () => field.value.trim() || fallback
    const go = button('accept-submit', submit, async () => {
      const text = value()
      if (!text || (fits && !fits(text))) return
      modal.close()
      const ok = await perform(task, action, { item: item?.id ?? '', text, review: item?.act?.review ?? '' })
      if (ok) drafts.delete(key)
    }, { class: 'primary' })
    const update = () => { go.disabled = !(optional || field.value.trim()) || Boolean(fits && !fits(value())) }
    field.addEventListener('input', () => { drafts.set(key, field.value); update() })
    update()
    modal.replaceChildren(...[
      el('header', {}, el('strong', { id: 'accept-title' }, title),
        button('accept-close', icon('close'), () => modal.close(), { 'aria-label': tr('关闭', 'Close') })),
      el('p', { class: 'accept-subject' }, item?.text ?? task.title),
      about && el('pre', { tabindex: '0' }, about),
      hint && el('p', { class: 'dim' }, hint),
      field,
      el('footer', {}, button('accept-cancel', tr('取消', 'Cancel'), () => modal.close()), go),
    ].filter(Boolean))
    modal.showModal()
    field.focus()
  }

  const handoff = task => form(task, {
    kind: 'checkpoint', action: 'checkpoint', title: tr('补交接记录', 'Update handoff'),
    hint: tr('写清现在的状态、做过的决定和下一步。', 'Say where the work stands, what was decided and what comes next.'),
    label: tr('交接记录', 'Handoff note'), submit: tr('保存', 'Save'),
  })

  function item(task, one) {
    if (!usable(task)) return null
    const { tree } = task.acceptance
    const { demo, board } = context()
    const acts = itemActions(one, tree, demo)
    const how = verdict(one, tree)
    const can = allowed()
    const off = locked(task)
    const requests = acts.approval ? board?.requests ?? [] : []
    const named = one.detail?.match(/waiting for the human: ([^—]*)/)?.[1].split(',').map(id => id.trim()) ?? []
    const request = requests.find(r => named.includes(r.id)) ?? requests.find(r => r.task === task.id) ??
      requests.find(r => !r.task && r.checkout === task.root)
    const buttons = [
      can && acts.confirm && button('confirm-' + one.id, acts.confirm.kind === 'review' ? tr('审阅并确认', 'Review') : tr('确认通过', 'Confirm'), () => {
        const act = acts.confirm
        form(task, {
          kind: 'attest', action: 'attest', item: one, title: tr('确认通过', 'Confirm this item'),
          about: act.about || '',
          hint: act.signer || one.signer
            ? tr(`这一项由 ${act.signer || one.signer} 签字确认。`, `${act.signer || one.signer} signs this item off.`)
            : tr('确认你已经核对过这一项。', 'Confirm that you checked this item.'),
          label: tr('补充说明（可选）', 'Note (optional)'),
          fallback: tr('在 Harness 桌面端确认通过', 'Confirmed in Harness Desktop'),
          optional: true, submit: tr('确认通过', 'Confirm'),
        })
      }, { class: 'confirm', disabled: off }),
      can && acts.handoff && button('handoff-' + one.id, tr('补交接记录', 'Update handoff'), () => handoff(task), { class: 'confirm', disabled: off }),
      request && button('approval-' + one.id, tr('查看审批', 'Review request'), () => review(request.id), { class: 'confirm' }),
      can && acts.waive && button('waive-' + one.id, tr('豁免', 'Waive'), () => form(task, {
        kind: 'waive', action: 'waive', item: one, title: tr('豁免这一项', 'Waive this item'),
        hint: tr('豁免原因会留在任务记录里。', 'The reason stays on the task record.'),
        label: tr('豁免原因', 'Reason'), submit: tr('豁免', 'Waive'),
      }), { disabled: off }),
    ].filter(Boolean)
    const cli = acts.cli && {
      on: tr(`需要一次针对 ${acts.cli.about} 的通过运行来确认，请在命令行处理。`, `Needs a passing run about ${acts.cli.about}. Use the command line.`),
      reviewer: tr('交付文件需要另一个审阅会话确认，请在命令行处理。', 'A delivered file needs another reviewer session. Use the command line.'),
      stale: tr('审阅的文件已变化，请在命令行重新发起审阅。', 'The reviewed file changed. Start the review again on the command line.'),
    }[acts.cli.reason]
    const shown = how === 'fail' && one.detail && !acts.confirm?.about && !one.detail.startsWith('no check command:')
    const detail = shown && (one.detail === 'not run on this tree yet' ? tr('还没有在当前代码上运行。', 'Not run on this code yet.') : one.detail)
    const notes = [
      acts.check && el('code', { class: 'accept-check' }, acts.check),
      cli && el('p', { class: 'dim' }, cli),
      detail && el('p', { class: 'dim accept-detail' }, detail),
    ].filter(Boolean)
    return buttons.length || notes.length ? { buttons, notes } : null
  }

  function bar(task) {
    if (!usable(task)) return null
    const { demo, orca } = context()
    const info = task.acceptance.accept
    const outcome = outcomes.get(task.id)
    const result = outcome && el('details', { class: 'accept-outcome', 'data-key': 'accept-outcome', open: true },
      el('summary', { class: 'bad' }, tr('这一步没有完成', 'This step did not finish')),
      el('pre', { tabindex: '0' }, outcome.text))
    if (info?.missing) return el('footer', { class: 'acceptbar' }, el('p', { class: 'bad' }, tr('找不到任务的项目文件夹，无法验收。', 'The task folder is missing.')))
    if (!allowed()) return el('footer', { class: 'acceptbar' },
      el('p', { class: 'dim' }, tr('开启桌面端操作（登记 desktop 通道）后，可以在这里验收并关闭任务。', 'Register the desktop channel to accept and close tasks here.')),
      el('p', { class: 'dim' }, tr('在你自己的终端运行一次（不要让 Agent 代劳）：', 'Run this once in your own terminal, not through an agent:')),
      el('pre', { tabindex: '0', 'data-key': 'accept-allow' }, 'harness auth channel desktop'),
      el('div', { class: 'acceptactions' }, button('accept-enable', tr('开启桌面端操作', 'Enable actions'), async () => {
        try {
          await invoke('setup_approvals')
          await refresh()
        } catch (error) { say(wrong(error), 'error') }
      }, { class: 'primary' })))
    const off = locked(task)
    const ready = closable(task)
    const left = openList(task)
    const busy = running?.id === task.id
    const status = busy && running.saved ? tr('已保存，正在更新结果…','Saved, refreshing…')
      : busy
      ? ({ check: tr('正在运行检查…', 'Running checks…'), done: tr('正在复核并关闭…', 'Checking and closing…') }[running.action] ?? tr('正在保存…', 'Saving…'))
      : task.refreshFailed ? tr('请刷新验收结果后再操作。','Refresh checks before continuing.')
      : task.rereading ? tr('正在更新验收结果…','Refreshing checks…')
      : !task.acceptance.items.length ? tr('还没有验收项。可先记录进展和下一步。','No checks yet. Record progress and a next step first.')
      : ready ? tr('全部检查已完成，可以关闭任务。', 'Every check is settled. The task can be closed.')
      : info?.handoff?.length && !left.length ? tr('关闭前请先补写交接记录。', 'Update the handoff before closing.')
      : task.acceptance.tree !== 'same' ? tr('先运行检查，确认当前代码的验收结果。', 'Run the checks on the current code first.')
      : left.length ? tr(`还有 ${left.length} 项未通过。`, `${left.length} still open.`)
      : tr('还有检查需要实际运行。', 'Some checks still need to run.')
    return el('footer', { class: 'acceptbar' },
      result,
      el('p', { class: ready && !off ? 'good' : 'dim', role: 'status' }, (busy || task.rereading) && el('span', { class: 'spinner' }), status),
      el('div', { class: 'acceptactions' },
        button('accept-check', tr('运行检查', 'Run checks'), () => perform(task, 'check'), {
          disabled: off, title: tr('运行这个任务和项目配置的检查命令', 'Runs the checks configured for this task and project') }),
        button('accept-handoff', tr('补交接记录', 'Update handoff'), () => handoff(task), { disabled: off }),
        !demo && orca && left.length > 0 && button('accept-agent', tr('交给 Agent', 'Ask agent'), () => orca.draft(task,
          '「' + task.title + '」' + tr('以下验收项还没通过，请处理并验证。不要代我审批或发布：\n', ' These checks are still open. Fix and verify them. Do not approve or publish for me:\n') +
          left.map(one => '- ' + one.id + ' ' + one.text + (one.detail && one.detail !== 'not run on this tree yet' ? ' — ' + one.detail.replace(/\s+/g, ' ').slice(0, 200) : '')).join('\n')), { disabled: off }),
        button('accept-done', tr('验收并关闭', 'Accept and close'), () => form(task, {
          kind: 'done', action: 'done', title: tr('验收并关闭', 'Accept and close'),
          hint: tr('用一句话写结果，至少 8 个字。关闭前会再完整检查一次。', 'State the outcome in one line, at least 8 characters. Every check runs again before closing.'),
          label: tr('结果说明', 'Outcome'), fits: summaryFits, submit: tr('关闭任务', 'Close task'),
        }), { class: 'primary', disabled: off || !ready })))
  }

  return { item, bar, active: () => modal.open, busy: () => Boolean(running) }
}
