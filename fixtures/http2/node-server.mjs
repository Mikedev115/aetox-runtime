// The node reference for the server half: the same server, the same handler,
// the same output — run by node instead of this runtime, so our client is
// measured against the implementation it is meant to match.
//
//   node fixtures\http2\node-server.mjs
//
// It prints `LISTENING <port>` and closes itself after 20 s.
import http2 from 'node:http2';
import fs from 'node:fs';

const cert = fs.readFileSync('fixtures/tls/cert.pem', 'utf8');
const key = fs.readFileSync('fixtures/tls/key.pem', 'utf8');

const server = http2.createSecureServer({cert, key, allowHTTP1: true});

function answer(stream, method, path, status, body) {
  stream.respond({':status': status, 'content-type': 'text/plain'});
  stream.end(body);
  console.log(method + ' ' + path + ' -> ' + status + ' ' + body);
}

server.on('stream', (stream, headers) => {
  const method = headers[':method'];
  const path = headers[':path'];
  if (method === 'POST' && path === '/echo') {
    const chunks = [];
    stream.on('data', (c) => chunks.push(c));
    stream.on('end', () => {
      const body = Buffer.concat(chunks).toString('utf8');
      answer(stream, method, path, 200, body);
    });
    return;
  }
  if (method === 'GET' && path === '/') {
    answer(stream, method, path, 200, 'hi');
    return;
  }
  answer(stream, method, path, 404, 'no');
});

server.on('error', (e) => {
  console.log('ERROR ' + e.message);
  process.exit(1);
});

server.listen(0, '127.0.0.1', () => {
  console.log('LISTENING ' + server.address().port);
});

setTimeout(() => {
  server.close(() => process.exit(0));
}, 20000);
