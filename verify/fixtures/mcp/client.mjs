// The MCP client side of K14, run by Node with the MCP SDK's own
// StdioClientTransport: it starts an Aetox server as a child process over
// stdio, asks it for its tools, and calls `add`.
//
//   node verify/fixtures/mcp/client.mjs
//
// AETOX_RT    — the aetox-rt binary to run the server with
// AETOX_SERVER — the server file (the SDK's `StdioServerTransport` fixture)
//
// Prints one line per step and `MCP OK` at the end; a step that does not
// answer prints `MCP FAIL <step>: <what came back>` and exits 1.
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const rt = process.env.AETOX_RT;
const server = process.env.AETOX_SERVER;
if (!rt || !server) {
  console.log('MCP FAIL env: AETOX_RT and AETOX_SERVER are both required');
  process.exit(1);
}

const transport = new StdioClientTransport({
  command: rt,
  args: ['run', '-A', server],
  stderr: 'inherit',
});
const client = new Client({ name: 'aetox-k14', version: '1.0.0' }, { capabilities: {} });

try {
  await client.connect(transport);
  console.log('initialize ok');
  const tools = await client.listTools();
  const names = (tools.tools || []).map((t) => t.name);
  if (!names.includes('add')) {
    console.log('MCP FAIL tools/list: no add in ' + JSON.stringify(names));
    process.exit(1);
  }
  console.log('tools/list ok: ' + names.join(','));
  const res = await client.callTool({ name: 'add', arguments: { a: 1, b: 2 } });
  const text = (res.content || []).map((c) => c.text || '').join('');
  if (text.trim() !== '3') {
    console.log('MCP FAIL tools/call add: ' + JSON.stringify(res));
    process.exit(1);
  }
  console.log('tools/call add 1+2 -> ' + text.trim());
  await client.close();
  console.log('MCP OK');
} catch (e) {
  console.log('MCP FAIL ' + (e && e.stack ? e.stack.split('\n')[0] : String(e)));
  process.exit(1);
}
