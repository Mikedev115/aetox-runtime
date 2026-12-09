// A real MCP client on the other end of the pipe: initialize, tools/list,
// tools/call. This half runs under node (it needs the SDK and nothing from the
// runtime under test); the server half is what `aetox-rt run` starts.
//
//   node mcp-client.mjs [--cwd=<dir>] <command> [args...]
//
// --cwd is the directory the server runs in, and it is not decoration: an MCP
// server is a program in a project, and its imports resolve from where it runs.
// Started from the gate's own directory instead, `@modelcontextprotocol/sdk`
// is not on that path and node refuses the same file with
// `ERR_MODULE_NOT_FOUND` before the handshake begins.
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

const argv = process.argv.slice(2);
let cwd;
if (argv[0] && argv[0].startsWith('--cwd=')) cwd = argv.shift().slice('--cwd='.length);
const [command, ...args] = argv;
const transport = new StdioClientTransport({ command, args, ...(cwd ? { cwd } : {}), stderr: 'ignore' });
const client = new Client({ name: 'aetox-gate', version: '1.0.0' });

await client.connect(transport);
console.log('initialize ok');

const listed = await client.listTools();
const has = listed.tools.some((t) => t.name === 'add');
console.log('tools/list add=' + (has ? 'yes' : 'no'));

const res = await client.callTool({ name: 'add', arguments: { a: 1, b: 2 } });
const text = Array.isArray(res.content) && res.content.length ? res.content[0].text : '';
console.log('tools/call add=' + text);

await client.close();
process.exit(has && text === '3' ? 0 : 1);
