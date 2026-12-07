// A real HTTP round trip inside this runtime: an http server on a port the OS
// assigns, and the runtime's own client talking to it.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\net\http-roundtrip.mjs
//
// Exit 0 means every assertion held. Anything else is a failure to fix, not a
// flake: both ends are the same process.
import http from 'node:http';
import assert from 'node:assert';

const results = [];

function check(name, fn) {
  try {
    fn();
    results.push('ok ' + name);
  } catch (e) {
    results.push('FAIL ' + name + ': ' + (e && e.message));
    process.exitCode = 1;
  }
}

const server = http.createServer((req, res) => {
  if (req.method === 'POST' && req.url === '/echo') {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      const body = Buffer.concat(chunks);
      res.writeHead(200, {
        'content-type': req.headers['content-type'] || 'application/octet-stream',
        'x-echo': 'yes',
        'x-body-length': String(body.length),
        'content-length': String(body.length),
      });
      res.end(body);
    });
    return;
  }
  if (req.method === 'GET' && req.url === '/hey') {
    res.setHeader('x-hey', 'there');
    res.end('hey');
    return;
  }
  if (req.method === 'GET' && req.url === '/streamed') {
    // Two writes with no content-length: the response has to go out chunked
    // for the client to see both pieces and the end.
    res.setHeader('content-type', 'text/plain');
    res.write('one,');
    res.write('two');
    res.end();
    return;
  }
  res.statusCode = 404;
  res.end('no');
});

function call(method, path, body, headers) {
  return new Promise((resolve, reject) => {
    const opts = {host: '127.0.0.1', port: server.address().port, method, path, headers: headers || {}};
    if (body !== undefined) opts.headers['content-length'] = String(Buffer.byteLength(body));
    const req = http.request(opts, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => {
        resolve({
          status: res.statusCode,
          headers: res.headers,
          httpVersion: res.httpVersion,
          body: Buffer.concat(chunks).toString('utf8'),
        });
      });
    });
    req.on('error', reject);
    if (body !== undefined) req.write(body);
    req.end();
  });
}

server.listen(0, '127.0.0.1', async () => {
  const addr = server.address();
  check('server.address()', () => {
    assert.strictEqual(addr.address, '127.0.0.1');
    assert.ok(addr.port > 0, 'port must be the one the OS assigned, got ' + addr.port);
  });

  try {
    const hey = await call('GET', '/hey');
    check('GET /hey status', () => assert.strictEqual(hey.status, 200));
    check('GET /hey body', () => assert.strictEqual(hey.body, 'hey'));
    check('GET /hey header', () => assert.strictEqual(hey.headers['x-hey'], 'there'));
    check('GET /hey content-length', () => assert.strictEqual(hey.headers['content-length'], '3'));
    check('GET /hey httpVersion', () => assert.strictEqual(hey.httpVersion, '1.1'));

    const sent = 'round trip: åäö 1234567890';
    const echo = await call('POST', '/echo', sent, {'content-type': 'text/plain; charset=utf-8'});
    check('POST /echo status', () => assert.strictEqual(echo.status, 200));
    check('POST /echo body', () => assert.strictEqual(echo.body, sent));
    check('POST /echo content-type', () =>
      assert.strictEqual(echo.headers['content-type'], 'text/plain; charset=utf-8'));
    check('POST /echo byte length', () =>
      assert.strictEqual(echo.headers['x-body-length'], String(Buffer.byteLength(sent))));

    const streamed = await call('GET', '/streamed');
    check('GET /streamed body', () => assert.strictEqual(streamed.body, 'one,two'));
    check('GET /streamed chunked', () =>
      assert.strictEqual(streamed.headers['transfer-encoding'], 'chunked'));

    const missing = await call('GET', '/nope');
    check('GET /nope status', () => assert.strictEqual(missing.status, 404));
    check('GET /nope body', () => assert.strictEqual(missing.body, 'no'));
  } catch (e) {
    results.push('FAIL request: ' + (e && e.message));
    process.exitCode = 1;
  }

  for (const line of results) console.log(line);
  console.log('http-roundtrip ' + (process.exitCode ? 'FAILED' : 'ok') + ' ' + results.length + ' checks');
  server.close(() => {
    process.exit(process.exitCode || 0);
  });
});
