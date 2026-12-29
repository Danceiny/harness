// Run in a user-registered host process. Never expose the callback as an agent tool.
import { execFile } from 'node:child_process';
import { isAbsolute } from 'node:path';
import { promisify } from 'node:util';

const exec = promisify(execFile);

export function codexApprovalHost({ binary, cwd, present }) {
  if (!isAbsolute(binary) || !isAbsolute(cwd)) throw Error('Pin the binary and checkout');
  if (process.env.HARNESS_HUMAN_CHANNEL !== 'codex') throw Error('No Codex host channel');
  return approvalFlow(async args => {
    // The authorized desktop host supplies its own process environment.
    // A returned card carries the request state even on exit 3 or 4.
    let result;
    try {
      result = await exec(binary, ['auth', ...args], { cwd, timeout: 15000 });
    } catch (err) {
      if (![3, 4].includes(err.code) || !err.stdout) throw err;
      result = err;
    }
    return JSON.parse(result.stdout);
  }, present);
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
  const quote = value => JSON.stringify(value).replace(/[\u2028\u2029\u202a-\u202e\u2066-\u2069]/gu,
    ch => '\\u' + ch.charCodeAt(0).toString(16));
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
