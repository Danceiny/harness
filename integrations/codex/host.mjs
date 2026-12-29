// Start only inside the separately registered, human-controlled relay.
// The tool accepts an ID. A tool argument can never supply the decision.
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { z } from 'zod';
import { codexApprovalHost } from './approval.mjs';

const [binary, cwd] = process.argv.slice(2);
const server = new McpServer({name:'harness-approval', version:'1.0.0'});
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
  }
});
server.registerTool('present_request', {
  description:'Show a pending harness request from any worktree of the pinned repository to the human once.',
  inputSchema:z.strictObject({id:z.string().regex(/^R-\d{8}-[0-9a-f]{6}$/)}),
}, async ({id}) => {
  const {state,via,once,next,unavailable,binding,chat,expires,guidance} = await decide(id);
  return {content:[{type:'text',text:JSON.stringify({id,state,via,once,next,unavailable,binding,chat,expires,guidance})}]};
});
await server.connect(new StdioServerTransport());
