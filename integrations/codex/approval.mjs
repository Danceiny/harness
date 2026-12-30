// Run in a user-registered host process. Never expose the callback as an agent tool.
import { execFile } from 'node:child_process';
import { isAbsolute } from 'node:path';
import { promisify } from 'node:util';

const exec = promisify(execFile);

export function codexApprovalHost({ binary, cwd, present, presentList }) {
  if (!isAbsolute(binary) || !isAbsolute(cwd)) throw Error('Pin the binary and checkout');
  if (process.env.HARNESS_HUMAN_CHANNEL !== 'codex') throw Error('No Codex host channel');
  // The authorized desktop host supplies its own process environment.
  // A returned card carries the request state even on exit 3 or 4.
  const call = async args => {
    let result;
    try {
      result = await exec(binary, ['auth', ...args], { cwd, timeout: 15000 });
    } catch (err) {
      if (![3, 4].includes(err.code) || !err.stdout) throw err;
      result = err;
    }
    return JSON.parse(result.stdout);
  };
  const decide = approvalFlow(call, present);
  // One message for everything that waits: the numbered options of a list.
  decide.list = presentList === undefined
    ? () => { throw Error('This host presents single cards only'); }
    : listFlow(call, presentList);
  return decide;
}

// Quote file-controlled text so it cannot add lines to the host's instructions.
const quote = value => JSON.stringify(value).replace(/[\u2028\u2029\u202a-\u202e\u2066-\u2069]/gu,
  ch => '\\u' + ch.charCodeAt(0).toString(16));

// Keep the complete change list on screen. The request summary may be truncated.
function presentAction(action) {
  if (action.origin !== 'contract' || action.level === 'red') {
    return JSON.stringify(action, null, 2);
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

// Every option of a list on screen, in the order and with the numbers harness gave
// them. An option this host cannot present says why, and which other ways confirm it.
function renderList(list) {
  return list.options.map(option => {
    const lines = [
      `${option.number}. ${quote(option.summary)}`,
      `   ${option.id} · ${quote(option.project)}`,
    ];
    if (option.state !== 'pending') {
      lines.push(`   ${option.state} · ${option.next}`);
      const result = option.action_result;
      if (option.state === 'used' && result) {
        lines.push(`   result: ${result.ok === true ? 'ok' : result.ok === false ? 'failed' : 'not seen'}${result.at ? ' · ' + quote(result.at) : ''}`);
      }
      return lines.join('\n');
    }
    const host = (option.entries ?? []).find(e => e.via === 'host');
    const unavailable = option.unavailable ?? (host && !host.available ? host.reason : null);
    if (unavailable) {
      lines.push(`   No button here: ${unavailable}.`);
      for (const entry of (option.entries ?? []).filter(e => e.available && e.via !== 'host')) {
        lines.push(`   ${entry.via}: ${entry.approve}   or   ${entry.deny}`);
      }
    }
    return lines.join('\n');
  }).join('\n');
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

// presentList must be a host-owned UI primitive for a whole list. It renders the
// text as given and returns null on dismissal, or an array of {number, choice,
// typed}: one entry per option the human decided, where choice is the exact
// approve or deny object of that option and typed holds their own characters for
// a red line. An option they left out stays pending. A transcript string, free
// text or a model-generated object cannot select an option.
export function listFlow(call, presentList) {
  return async function decideList() {
    const read = async id => {
      const list = await call(id === undefined ? ['codex-list'] : ['codex-list', id]);
      if (list.version !== 1 || !/^L-[a-f0-9]{8}$/.test(list.list ?? '') ||
          !/^[a-f0-9]{64}$/.test(list.binding ?? '') || !Array.isArray(list.options)) {
        throw Error('Unexpected list or version');
      }
      return list;
    };
    const list = await read();
    const hostEntry = option => (option.entries ?? []).find(entry => entry.via === 'host');
    const offered = Object.freeze(list.options
      .filter(option => option.state === 'pending' && !option.unavailable &&
        hostEntry(option)?.available === true &&
        Number.isInteger(option.number) && /^[a-f0-9]{64}$/.test(option.binding ?? ''))
      .map(option => Object.freeze({
        number: option.number,
        id: option.id,
        binding: option.binding,
        label: `${option.number}. ${option.summary}`,
        ...(option.level === 'red' ? { level: 'red', target: option.target } : {}),
        approve: Object.freeze({ label: `Approve ${option.number} once` }),
        deny: Object.freeze({ label: `Deny ${option.number}` }),
      })));
    // Nothing to choose here is still a list: its options say which other ways confirm them.
    if (offered.length === 0) return list;
    const answered = await presentList({ text: renderList(list), options: offered });
    if (answered === null) return { ...list, next: 'dismissed' };
    if (!Array.isArray(answered)) throw Error('The list presenter returned no selection');
    const errors = new Map();
    const answeredNumbers = new Set();
    for (const item of answered) {
      const option = offered.find(o => o.number === item?.number);
      const selected = option && (item.choice === option.approve || item.choice === option.deny)
        ? item.choice : null;
      // Never submit what was not offered, and never an option twice.
      if (!selected || answeredNumbers.has(option.number)) continue;
      answeredNumbers.add(option.number);
      const typed = selected === option.approve && option.level === 'red' ? item.typed : undefined;
      if (selected === option.approve && option.level === 'red' &&
          (typeof typed !== 'string' || !typed.trim())) {
        continue;
      }
      const answer = selected === option.approve ? 'approve' : 'deny';
      // A timeout can happen after a durable decision. Only re-read in that case.
      try {
        await call(['codex-reply-list', list.list, '--answer', `${option.number}=${answer}`,
          '--binding', option.binding,
          ...(typed === undefined ? [] : [`--target=${typed.trim()}`])]);
      } catch (err) {
        errors.set(option.number, err);
      }
    }
    const receipt = await read(list.list);
    if (receipt.binding !== list.binding) throw Error('List changed');
    const refused = [];
    for (const number of answeredNumbers) {
      const option = receipt.options.find(o => o.number === number);
      if (!option) throw Error('The list no longer names option ' + number);
      const wanted = answered.find(item => item?.number === number)?.choice;
      if (option.state === 'pending') {
        // Still pending after the submission: this option alone failed and stays unhandled.
        const error = errors.get(number) ??
          Error('No decision recorded. Check host delivery before retrying.');
        refused.push({number, reason: String(error?.message ?? error).split('\n')[0]});
        continue;
      }
      if (option.state === 'approved' &&
          (wanted?.label !== `Approve ${number} once` || option.via !== 'channel:codex' ||
           option.once !== true)) {
        throw Error('Another decision won the race. Inspect the authoritative receipt.');
      }
    }
    // A partial failure names only the options that did not go through: one decided option is
    // never offered or replayed again.
    const unhandled = receipt.options
      .filter(o => o.state === 'pending')
      .map(o => ({ number: o.number, id: o.id }));
    return { ...receipt, unhandled, refused };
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
