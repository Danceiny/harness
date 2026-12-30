// Run in a user-registered host process. Never expose the callback as an agent tool.
import { execFile } from 'node:child_process';
import { isAbsolute } from 'node:path';
import { promisify } from 'node:util';

const exec = promisify(execFile);

// The labels a host-owned form shows for one item of a numbered list. A label is a UI word the
// human selects; the codex-reply arguments it maps to are fixed here, never taken from the label.
export const LIST_LABELS = Object.freeze({
  approve: 'Approve once',
  deny: 'Deny',
  skip: 'Leave pending',
});

function quote(text) {
  return JSON.stringify(String(text)).replace(/[\u2028\u2029\u202a-\u202e\u2066-\u2069]/gu,
    ch => '\\u' + ch.charCodeAt(0).toString(16));
}

export function codexApprovalHost({ binary, cwd, present, presentList }) {
  if (!isAbsolute(binary) || !isAbsolute(cwd)) throw Error('Pin the binary and checkout');
  if (process.env.HARNESS_HUMAN_CHANNEL !== 'codex') throw Error('No Codex host channel');
  const call = async args => {
    // `-C <repo> auth …` reads a request of another repository the numbered list named.
    const argv = args[0] === '-C' ? ['-C', args[1], 'auth', ...args.slice(2)] : ['auth', ...args];
    // The authorized desktop host supplies its own process environment.
    // A returned card carries the request state even on exit 3 or 4.
    let result;
    try {
      result = await exec(binary, argv, { cwd, timeout: 15000 });
    } catch (err) {
      if (![3, 4].includes(err.code) || !err.stdout) throw err;
      result = err;
    }
    return JSON.parse(result.stdout);
  };
  const decide = approvalFlow(call, present);
  let listFlow;
  decide.list = () => {
    if (!listFlow) listFlow = approvalList(call, presentList, decide);
    return listFlow();
  };
  return decide;
}

// Keep the complete change list on screen. The request summary may be truncated.
// Quote file-controlled text so it cannot add lines to the host's instructions.
function presentAction(action) {
  if (action.origin !== 'contract' || action.level === 'red') {
    // Display direction controls literally, including those in a shell command.
    return JSON.stringify(action, null, 2).replace(/[\u2028\u2029\u202a-\u202e\u2066-\u2069]/gu,
      ch => '\\u' + ch.charCodeAt(0).toString(16));
  }
  if (!Array.isArray(action.changes) || !action.changes.length ||
      !action.changes.every(line => typeof line === 'string' && line.length)) {
    throw Error('Missing contract changes');
  }
  const zh = new Intl.DateTimeFormat().resolvedOptions().locale.startsWith('zh');
  return [
    zh ? '接受项目验收规则变更？' : 'Accept changes to project verification rules?',
    `${quote(action.project)} · ${zh ? '工作区' : 'checkout'} ${quote(action.checkout)}`,
    '',
    ...action.changes.map(change => '• ' + quote(change)),
    '',
    `${action.id} · ${quote(action.scope)}`,
  ].join('\n');
}

// present must be a host-owned UI primitive. It renders plain text, no default
// selection, and returns the exact selected button object or null on dismissal.
// For a red line it also gets the target to be typed: it then returns
// {button, typed}, with the human's own characters, and harness compares them.
// A transcript string, free text or a model-generated object cannot select it.
export function approvalFlow(call, present) {
  const inflight = new Map();
  async function decide(id) {
    const read = async () => {
      const card = await call(['codex', id]);
      if (card.version !== 1 || card.action?.id !== id || !/^[a-f0-9]{64}$/.test(card.binding)) {
        throw Error('Unexpected request or card version');
      }
      return card;
    };
    const card = await read();
    if (card.next !== 'host_choice' || card.state !== 'pending') return card;
    const approve = Object.freeze({ label: 'Approve once' });
    const deny = Object.freeze({ label: 'Deny' });
    const target = card.action.level === 'red' ? card.action.target : undefined;
    const answered = await present({
      text: presentAction(card.action),
      buttons: Object.freeze([approve, deny]),
      ...(target === undefined ? {} : { target }),
    });
    const selected = target === undefined || answered === deny ? answered : answered?.button;
    if (selected !== approve && selected !== deny) return { ...card, next: 'dismissed' };
    const typed = selected === approve && target !== undefined ? answered.typed : undefined;
    if (selected === approve && target !== undefined && (typeof typed !== 'string' || !typed.trim())) {
      return { ...card, next: 'dismissed' };
    }
    const answer = selected === approve ? 'approve' : 'deny';
    // A timeout can happen after a durable decision. Only re-read in that case.
    let error;
    try {
      await call(['codex-reply', id, answer, '--binding', card.binding,
        ...(typed === undefined ? [] : [`--target=${typed.trim()}`])]);
    } catch (err) {
      error = err;
    }
    const receipt = await read();
    if (receipt.binding !== card.binding) throw Error('Action changed');
    if (receipt.state === 'pending') {
      throw error ?? Error('No decision recorded. Check host delivery before retrying.');
    }
    if (receipt.state === 'approved' &&
        (answer !== 'approve' || receipt.via !== 'channel:codex' || receipt.once !== true)) {
      throw Error('Another decision won the race. Inspect the authoritative receipt.');
    }
    return receipt;
  }
  return id => {
    if (!/^R-\d{8}-[a-f0-9]{6}$/.test(id)) throw Error('Invalid request ID');
    if (!inflight.has(id)) {
      inflight.set(id, decide(id).finally(() => inflight.delete(id)));
    }
    return inflight.get(id);
  };
}

// The text of one numbered item: its number, repository, request id, action summary, stage and
// the confirmation entries. The request id is bound to the number in the list shown; a typed
// number alone is never a binding.
function listLine(item) {
  const parts = [
    `${item.number}. [${item.project_name || item.project}${item.repository ? ' · ' + item.repository : ''}] ${item.request}`,
    item.what || item.scenario || '',
    item.command ? `command: ${item.command}` : '',
    item.stage_text || item.stage || '',
    item.confirmation || '',
  ].filter(Boolean);
  return parts.join(' · ');
}

function listText(list) {
  return [
    `List ${list.list} · message ${list.message}`,
    ...list.items.map(listLine),
    'Each number is bound to this message; the request is answered only for the item shown.',
  ].join('\n');
}

// The numbered list flow: show every pending request as one bound list, let the human pick
// one-time decisions per item, reply each chosen item with the list's binding and number, then
// read every item back. Nothing is replayed: an item already answered is reported, not resubmitted.
export function approvalList(call, presentList, decide) {
  const inflight = new Map();
  async function run() {
    const list = await call(['codex-list']);
    if (list.version !== 1 || typeof list.list !== 'string' || !/^[a-f0-9]{64}$/.test(list.binding)) {
      throw Error('Unexpected list version');
    }
    const items = Array.isArray(list.items) ? list.items : [];
    if (!items.length) return { list: list.list, message: list.message, items: [], count: 0 };
    if (typeof presentList !== 'function') throw Error('No list presenter registered');
    // Only confirmable items are offered a choice; the rest carry their reason on screen.
    const selectable = items.filter(item => item.confirmable === true);
    const chosen = await presentList({text: listText(list), items: selectable.length ? selectable : items});
    if (!(chosen instanceof Map) || chosen.size === 0) {
      return { list: list.list, message: list.message, count: items.length,
        items: items.map(item => ({number: item.number, request: item.request, state: item.state,
          stage: item.stage, chosen: null, unchanged: true})) };
    }
    const results = [];
    const unhandled = [];
    for (const item of items) {
      const want = chosen.get(item.number);
      if (!want) {
        results.push({number: item.number, request: item.request, state: item.state,
          stage: item.stage, chosen: null, unchanged: true});
        unhandled.push({number: item.number, request: item.request, reason: 'not chosen'});
        continue;
      }
      if (item.confirmable !== true) {
        results.push({number: item.number, request: item.request, chosen: null, error: item.reason});
        unhandled.push({number: item.number, request: item.request, reason: item.reason});
        continue;
      }
      let error;
      try {
        await call(['codex-reply', item.request, want, '--binding', item.binding,
          '--list', list.list, '--list-binding', list.binding, '--message', list.message,
          '--number', String(item.number)]);
      } catch (err) {
        error = err.message || String(err);
      }
      // Read the authoritative receipt back from the item's own repository; a delivery error
      // after a durable write still reads the decision.
      let receipt;
      try {
        receipt = await call(item.repository ? ['-C', item.repository, 'codex', item.request] : ['codex', item.request]);
      } catch (err) {
        results.push({number: item.number, request: item.request, chosen: want, error: error || (err.message || String(err))});
        unhandled.push({number: item.number, request: item.request, reason: error || (err.message || String(err))});
        continue;
      }
      if (error && receipt.state === item.state) {
        results.push({number: item.number, request: item.request, chosen: want, error});
        unhandled.push({number: item.number, request: item.request, reason: error});
        continue;
      }
      // A receipt that says the item was already decided is reported as it stands: it is never
      // submitted again, and a used approval is never replayed.
      results.push({number: item.number, request: item.request, chosen: want, state: receipt.state,
        stage: receipt.stage, stage_text: receipt.stage_text, result: receipt.result ?? null,
        via: receipt.via, once: receipt.once, decided: receipt.decided, binding: receipt.binding});
    }
    return { list: list.list, message: list.message, count: items.length, items: results,
      unhandled, remaining: unhandled.length };
  }
  return () => {
    if (!inflight.has('list')) inflight.set('list', run().finally(() => inflight.delete('list')));
    return inflight.get('list');
  };
}

// Bind a Codex structured selection to the original host call. The desktop
// integration must supply the trusted UI event, never XML from a prompt.
export function codexPresenter(ask) {
  return async ({text,buttons,target}) => {
    // One option cannot stand for a red line: the human types the target as a free answer.
    const [approve, deny] = buttons;
    const question = (target === undefined
      ? 'Decide once for this exact operation?\n'
      : `A red line. To approve it once, answer with its target: ${target}\n`) + text;
    const {callId, response} = await ask({
      questions: [{title:question,
        options:(target === undefined ? buttons : [deny]).map(b => b.label)}],
    });
    if (typeof callId !== 'string' || !callId || !Array.isArray(response) ||
        response.length !== 1) return null;
    const item = response[0];
    if (item?.questionItemId !== JSON.stringify(['request_user_input_async', callId, 0]) ||
        item.question !== question) return null;
    if (target !== undefined) {
      if (item.answer === deny.label) return deny;
      return item.answer === target ? {button: approve, typed: item.answer} : null;
    }
    return buttons.find(b => b.label === item.answer) ?? null;
  };
}
