// A tiny MCP server with no dependencies, for internal/mcpsupervisor's test and
// verify/mcp-server.ps1: it answers initialize, ping, tools/list and
// tools/call, and with mode "hog" its hog tool never answers — it allocates
// until the supervisor's RSS watchdog kills the tree.
//
//   node server.mjs <name> <echo|hog>
import readline from 'node:readline';

const name = process.argv[2] || 'srv';
const mode = process.argv[3] || 'echo';

const send = (o) => process.stdout.write(JSON.stringify(o) + '\n');

const tools = [
  {
    name: 'echo',
    description: name + ' echoes text',
    inputSchema: { type: 'object', properties: { text: { type: 'string' } } },
  },
];
if (mode === 'hog') {
  tools.push({
    name: 'hog',
    description: 'allocates until the supervisor kills it',
    inputSchema: { type: 'object', properties: {} },
  });
}

const rl = readline.createInterface({ input: process.stdin });
rl.on('line', (line) => {
  let m;
  try {
    m = JSON.parse(line);
  } catch {
    return;
  }
  if (m.method === 'initialize') {
    send({
      jsonrpc: '2.0',
      id: m.id,
      result: {
        protocolVersion: '2024-11-05',
        capabilities: { tools: {} },
        serverInfo: { name, version: '0.0.1' },
      },
    });
    return;
  }
  if (m.method === 'notifications/initialized') return;
  if (m.method === 'ping') {
    send({ jsonrpc: '2.0', id: m.id, result: {} });
    return;
  }
  if (m.method === 'tools/list') {
    send({ jsonrpc: '2.0', id: m.id, result: { tools } });
    return;
  }
  if (m.method === 'tools/call') {
    const tool = m.params && m.params.name;
    const args = (m.params && m.params.arguments) || {};
    if (tool === 'echo') {
      send({
        jsonrpc: '2.0',
        id: m.id,
        result: { content: [{ type: 'text', text: String(args.text ?? name) }], isError: false },
      });
      return;
    }
    if (tool === 'hog') {
      const keep = [];
      for (;;) keep.push(Buffer.alloc(2 * 1024 * 1024, 1));
    }
    send({
      jsonrpc: '2.0',
      id: m.id,
      result: { content: [{ type: 'text', text: 'unknown tool: ' + tool }], isError: true },
    });
    return;
  }
  if (m.id !== undefined) {
    send({ jsonrpc: '2.0', id: m.id, error: { code: -32601, message: 'method not found: ' + m.method } });
  }
});
