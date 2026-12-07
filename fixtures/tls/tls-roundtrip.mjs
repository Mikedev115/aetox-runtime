// TLS end to end inside this runtime: an https server with the certificate in
// this folder, and three clients that must all reach it, plus one that must be
// refused. Both ends are the same process, so a failure is never a flake.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\tls\tls-roundtrip.mjs
//
// The certificates in this folder are a two-file chain: ca.pem signs
// cert.pem (CN=localhost, IP:127.0.0.1 in its SAN list). A self-signed leaf
// would prove less, because rustls will not take a CA certificate as one —
// and the chain is what the last check relies on when the root is missing.
import https from 'node:https';
import tls from 'node:tls';
import fs from 'node:fs';
import assert from 'node:assert';

const cert = fs.readFileSync('fixtures/tls/cert.pem', 'utf8');
const key = fs.readFileSync('fixtures/tls/key.pem', 'utf8');
const ca = fs.readFileSync('fixtures/tls/ca.pem', 'utf8');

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

const server = https.createServer({cert, key}, (req, res) => {
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    res.setHeader('x-tls', 'yes');
    if (req.url === '/echo') {
      res.end(Buffer.concat(chunks));
      return;
    }
    res.end('secure hello');
  });
});

function call(opts, body) {
  return new Promise((resolve, reject) => {
    const req = https.request(opts, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () =>
        resolve({
          status: res.statusCode,
          headers: res.headers,
          body: Buffer.concat(chunks).toString('utf8'),
        })
      );
    });
    req.on('error', reject);
    req.end(body === undefined ? undefined : body);
  });
}

server.listen(0, '127.0.0.1', async () => {
  const port = server.address().port;
  check('server.address() port', () => assert.ok(port > 0, 'port ' + port));

  try {
    // 1. https.request, verifying against the certificate itself.
    const r1 = await call({host: '127.0.0.1', port, path: '/', ca: ca});
    check('https.request status', () => assert.strictEqual(r1.status, 200));
    check('https.request body', () => assert.strictEqual(r1.body, 'secure hello'));
    check('https.request header', () => assert.strictEqual(r1.headers['x-tls'], 'yes'));

    // 2. a POST body through TLS, so the write path is exercised too.
    const r2 = await call(
      {
        host: '127.0.0.1',
        port,
        path: '/echo',
        method: 'POST',
        ca: ca,
        headers: {'content-type': 'text/plain'},
      },
      'through the handshake åäö'
    );
    check('https POST echo', () => assert.strictEqual(r2.body, 'through the handshake åäö'));

    // 3. tls.connect with the certificate turned off, raw bytes over the socket.
    const raw = await new Promise((resolve, reject) => {
      const s = tls.connect({host: '127.0.0.1', port, rejectUnauthorized: false});
      let out = '';
      let authorized = null;
      let protocol = null;
      let sawSecure = false;
      s.on('secureConnect', () => {
        sawSecure = true;
        authorized = s.authorized;
        protocol = s.getProtocol();
        s.write('GET /raw HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n');
      });
      s.on('data', (c) => {
        out += c.toString();
      });
      s.on('end', () => resolve({out, authorized, protocol, sawSecure}));
      s.on('error', reject);
    });
    check('tls.connect fires secureConnect', () => assert.strictEqual(raw.sawSecure, true));
    check('tls.connect rejectUnauthorized:false', () => assert.strictEqual(raw.authorized, false));
    check('tls.connect protocol', () => assert.strictEqual(raw.protocol, 'TLSv1.3'));
    check('tls.connect read', () => assert.ok(raw.out.indexOf('secure hello') >= 0, raw.out));

    // 4. the same server with no CA must be refused: verification is on by
    //    default, and a runtime that quietly accepted this would be the bug.
    const refused = await new Promise((resolve) => {
      const req = https.request({host: '127.0.0.1', port, path: '/', method: 'GET'}, () =>
        resolve(null)
      );
      req.on('error', (e) => resolve(e));
      req.end();
    });
    check('self-signed refused without ca', () =>
      assert.ok(refused && /certificate|handshake|tls/i.test(refused.message), String(refused)));

    // 5. fetch refuses it for the same reason.
    const fetchErr = await fetch('https://127.0.0.1:' + port + '/').then(
      () => null,
      (e) => e
    );
    check('fetch refuses self-signed', () =>
      assert.ok(fetchErr && /certificate|handshake|tls/i.test(fetchErr.message), String(fetchErr)));
  } catch (e) {
    results.push('FAIL request: ' + (e && e.message));
    process.exitCode = 1;
  }

  for (const line of results) console.log(line);
  console.log('tls-roundtrip ' + (process.exitCode ? 'FAILED' : 'ok') + ' ' + results.length + ' checks');
  server.close(() => {
    process.exit(process.exitCode || 0);
  });
});
