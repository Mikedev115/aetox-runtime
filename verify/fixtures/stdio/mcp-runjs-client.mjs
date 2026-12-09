// The MCP client K14 needs: list `run_js`, call it with `console.log(1+1)`, and
// read the stdout the contract's result carries. Same SDK transport as
// mcp-client.mjs, a different server.
//
//   node mcp-runjs-client.mjs <command> [args...]
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const [command, ...args] = process.argv.slice(2);
const transport = new StdioClientTransport({ command, args, stderr: 'ignore' });
const client = new Client({ name: 'aetox-k14', version: '1.0.0' });

await client.connect(transport);
console.log('initialize ok');

const listed = await client.listTools();
const has = listed.tools.some((t) => t.name === 'run_js');
console.log('tools/list run_js=' + (has ? 'yes' : 'no'));

const res = await client.callTool({ name: 'run_js', arguments: { code: 'console.log(1+1)' } });
// The contract's result is {ok, ms, runtime, stdout, stderr, failure}; the text
// content form is accepted too, and both are read here.
let payload = res.structuredContent;
if (!payload && Array.isArray(res.content) && res.content.length) {
  try {
    payload = JSON.parse(res.content[0].text);
  } catch {
    payload = { stdout: String(res.content[0].text) };
  }
}
const stdout = String((payload && payload.stdout) || '').trim();
console.log('run_js stdout=' + stdout);

await client.close();
process.exit(has && stdout === '2' ? 0 : 1);
