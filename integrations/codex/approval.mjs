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

// present must be a host-owned UI primitive. It renders plain text, no default
// selection, and returns the exact selected button object or null on dismissal.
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
    const selected = await present({
      text: JSON.stringify(card.action, null, 2),
      buttons: Object.freeze([approve, deny]),
    });
    if (selected !== approve && selected !== deny) return { ...card, next: 'dismissed' };
    const answer = selected === approve ? 'approve' : 'deny';
    // A timeout can happen after a durable decision. Only re-read in that case.
    let error;
    try {
      await call(['codex-reply', id, answer, '--binding', card.binding]);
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
  return async ({text,buttons}) => {
    const question = 'Decide once for this exact operation?\n' + text;
    const {callId, response} = await ask({
      questions: [{title:question,options:buttons.map(b => b.label)}],
    });
    if (typeof callId !== 'string' || !callId || !Array.isArray(response) ||
        response.length !== 1) return null;
    const item = response[0];
    if (item?.questionItemId !== JSON.stringify(['request_user_input_async', callId, 0]) ||
        item.question !== question) return null;
    return buttons.find(b => b.label === item.answer) ?? null;
  };
}
