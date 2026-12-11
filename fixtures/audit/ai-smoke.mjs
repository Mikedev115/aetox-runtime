import http from 'node:http';
import Anthropic from '@anthropic-ai/sdk';
import OpenAI from 'openai';
import { z } from 'zod';
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import ts from 'typescript';

const out = [];
const srv = http.createServer((req, res) => {
  let body = '';
  req.on('data', c => body += c);
  req.on('end', () => {
    res.writeHead(200, { 'content-type': 'application/json' });
    if (req.url.includes('/v1/messages')) res.end(JSON.stringify({ id: 'msg_1', type: 'message', role: 'assistant', model: 'm', content: [{ type: 'text', text: 'pong' }], stop_reason: 'end_turn', usage: { input_tokens: 1, output_tokens: 1 } }));
    else res.end(JSON.stringify({ id: 'c1', object: 'chat.completion', created: 0, model: 'm', choices: [{ index: 0, message: { role: 'assistant', content: 'pong2' }, finish_reason: 'stop' }] }));
  });
});
await new Promise(r => srv.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${srv.address().port}`;
const a = new Anthropic({ apiKey: 'test', baseURL: base });
const m = await a.messages.create({ model: 'm', max_tokens: 5, messages: [{ role: 'user', content: 'ping' }] });
out.push('anthropic ' + m.content[0].text);
const o = new OpenAI({ apiKey: 'test', baseURL: base + '/v1' });
const c = await o.chat.completions.create({ model: 'm', messages: [{ role: 'user', content: 'ping' }] });
out.push('openai ' + c.choices[0].message.content);
out.push('zod ' + z.object({ n: z.number() }).safeParse({ n: 1 }).success);
const mcp = new McpServer({ name: 't', version: '1.0.0' });
mcp.tool('add', { a: z.number(), b: z.number() }, async ({ a, b }) => ({ content: [{ type: 'text', text: String(a + b) }] }));
out.push('mcp ' + typeof mcp.connect);
out.push('ts ' + (ts.version || Object.keys(ts).length));
srv.close();
console.log(out.join('\n'));
