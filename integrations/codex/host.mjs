// Start only inside the separately registered, human-controlled relay.
// The tool accepts an ID. A tool argument can never supply the decision.
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { z } from 'zod';
import { codexApprovalHost } from './approval.mjs';

const [binary, cwd] = process.argv.slice(2);
const server = new McpServer({name:'harness-approval', version:'1.0.0'});
// A red line is approved in its single card, where its target is typed. A list form leaves it
// pending: its reason names that card and the terminal.
const capability = () => {
  const found = server.server.getClientCapabilities()?.elicitation;
  if (!found || (!found.form && Object.keys(found).length)) {
    throw Error('Client does not support inline form elicitation');
  }
};
const decide = codexApprovalHost({
  binary, cwd,
  async present({text, buttons, target}) {
    capability();
    const response = await server.server.elicitInput({
      mode:'form',
      message:'Approve this operation once? Decline and Cancel leave this pending. Submit Deny explicitly to refuse.\n' + text,
      // Never a form without a field: a client that asks nobody accepts those by itself.
      requestedSchema: target === undefined
        ? {type:'object', required:['decision'], properties:{decision:{type:'string',
            title:'Decision', enum:buttons.map(button => button.label)}}}
        : {type:'object', required:['target'], properties:{target:{type:'string',
            title:'Target', description:`A red line: type ${target} to approve it, or Deny to refuse`}}},
    });
    // Clients can decline without showing a form. Only submitted content records a decision.
    if (response.action !== 'accept') return null;
    if (target === undefined && response.content?.decision === buttons[1].label) return buttons[1];
    if (target !== undefined && response.content?.target === buttons[1].label) return buttons[1];
    if (response.action === 'accept' && target !== undefined) {
      return {button: buttons[0], typed: response.content?.target};
    }
    if (response.action === 'accept' && response.content?.decision === buttons[0].label) {
      return buttons[0];
    }
    return null;
  },
  // One form for the whole list: every option the host may present gets its own
  // optional choice. Leaving an option empty leaves it pending; an accept with
  // nothing chosen submits nothing.
  async presentList({text, options}) {
    capability();
    const choosable = options.filter(option => option.level !== 'red');
    if (!choosable.length) return null;
    const properties = {};
    for (const option of choosable) {
      properties[`option_${option.number}`] = {type:'string', title:option.label,
        enum:[option.approve.label, option.deny.label]};
    }
    const response = await server.server.elicitInput({
      mode:'form',
      message:'Decide for each numbered option, one at a time. An option left empty stays pending.\n' + text,
      requestedSchema:{type:'object', properties},
    });
    if (response.action !== 'accept') return null;
    const answers = [];
    for (const option of choosable) {
      const value = response.content?.[`option_${option.number}`];
      if (value === option.approve.label) answers.push({number:option.number, choice:option.approve});
      else if (value === option.deny.label) answers.push({number:option.number, choice:option.deny});
    }
    return answers;
  },
});
server.registerTool('present_request', {
  description:'Show a pending harness request from any worktree of the pinned repository to the human once.',
  inputSchema:z.strictObject({id:z.string().regex(/^R-\d{8}-[0-9a-f]{6}$/)}),
}, async ({id}) => {
  const {state,via,once,next,unavailable,binding,chat,expires,guidance} = await decide(id);
  return {content:[{type:'text',text:JSON.stringify({id,state,via,once,next,unavailable,binding,chat,expires,guidance})}]};
});
server.registerTool('present_requests', {
  description:'Show every pending harness request of every repository as one numbered list, once.',
  inputSchema:z.strictObject({}),
}, async () => {
  const receipt = await decide.list();
  return {content:[{type:'text',text:JSON.stringify(receipt)}]};
});
await server.connect(new StdioServerTransport());
