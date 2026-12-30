// Start only inside the separately registered, human-controlled relay.
// The tools accept an ID (or a list id and its message digest). A tool argument can never supply the decision.
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { z } from 'zod';
import { codexApprovalHost, LIST_LABELS } from './approval.mjs';

const [binary, cwd] = process.argv.slice(2);
const server = new McpServer({name:'harness-approval', version:'1.0.0'});

// One required field per confirmable item: the human picks Approve once, Deny, or Leave pending.
// A client set to ask nobody may send an accept without the fields; that decides nothing.
function listForm(item) {
  return {type:'string', title:`#${item.number} ${item.project_name || item.project} · ${item.request}`,
    description:`${item.what}${item.command ? ' — ' + item.command : ''}\n${item.confirmation}`,
    enum:[LIST_LABELS.approve, LIST_LABELS.deny, LIST_LABELS.skip]};
}

const decide = codexApprovalHost({
  binary, cwd,
  async present({text, buttons, target}) {
    const capability = server.server.getClientCapabilities()?.elicitation;
    if (!capability || (!capability.form && Object.keys(capability).length)) {
      throw Error('Client does not support inline form elicitation');
    }
    const response = await server.server.elicitInput({
      mode:'form',
      message:'Approve this operation once? Decline denies it. Cancel leaves it pending.\n' + text,
      // Never a form without a field: a client that asks nobody accepts those by itself.
      requestedSchema: target === undefined
        ? {type:'object', required:['decision'], properties:{decision:{type:'string',
            title:'Decision', enum:[buttons[0].label]}}}
        : {type:'object', required:['target'], properties:{target:{type:'string',
            title:'Target', description:`A red line: type ${target} to approve it`}}},
    });
    if (response.action === 'decline') return buttons[1];
    if (response.action === 'accept' && target !== undefined) {
      return {button: buttons[0], typed: response.content?.target};
    }
    if (response.action === 'accept' && response.content?.decision === buttons[0].label) {
      return buttons[0];
    }
    return null;
  },
  async presentList({text, items}) {
    const capability = server.server.getClientCapabilities()?.elicitation;
    if (!capability || (!capability.form && Object.keys(capability).length)) {
      throw Error('Client does not support inline form elicitation');
    }
    const properties = {};
    const required = [];
    for (const item of items) {
      properties[String(item.number)] = listForm(item);
      required.push(String(item.number));
    }
    const response = await server.server.elicitInput({
      mode:'form',
      message:'Decide on each numbered request below. Leave pending leaves that item unanswered. Cancel leaves every item unanswered.\n' + text,
      requestedSchema:{type:'object', required, properties},
    });
    if (response.action !== 'accept') return null;
    const selected = new Map();
    for (const item of items) {
      const label = response.content?.[String(item.number)];
      if (label === LIST_LABELS.approve) selected.set(item.number, 'approve');
      else if (label === LIST_LABELS.deny) selected.set(item.number, 'deny');
      else if (label === LIST_LABELS.skip || label === undefined) continue;
      else throw Error(`Unexpected choice for item ${item.number}`);
    }
    return selected;
  },
});

server.registerTool('present_request', {
  description:'Show a pending harness request from any worktree of the pinned repository to the human once.',
  inputSchema:z.strictObject({id:z.string().regex(/^R-\d{8}-[0-9a-f]{6}$/)}),
}, async ({id}) => {
  const card = await decide(id);
  const {state,via,once,next,unavailable,binding,chat,expires,guidance,confirmations,confirmation} = card;
  return {content:[{type:'text',text:JSON.stringify({id,state,via,once,next,unavailable,binding,chat,expires,guidance,confirmations,confirmation})}]};
});

server.registerTool('present_requests', {
  description:'Show every waiting harness request as one numbered list bound to its message. Each item names its repository, request id, action summary and binding; the human picks one-time decisions per item, and each chosen decision is recorded against that item and read back.',
  inputSchema:z.strictObject({}),
}, async () => {
  const result = await decide.list();
  return {content:[{type:'text',text:JSON.stringify(result)}]};
});
await server.connect(new StdioServerTransport());
