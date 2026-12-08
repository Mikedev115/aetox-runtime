// The client half of the HTTP/2 wire test: three requests — a GET, a POST with
// a body, and a path the server does not have — one after the other, each
// answered by a line in the shape the server prints its own.
//
//   node fixtures\http2\client.mjs <port>
//
// `rejectUnauthorized: false` because the server presents the repository's
// test certificate. The same file is what `aetox-client.mjs` runs, so the two
// runtimes are compared on one implementation of the client.
import http2 from 'node:http2';

const port = Number(process.argv[2]);
const session = http2.connect('https://127.0.0.1:' + port, {rejectUnauthorized: false});

const plan = [
  {method: 'GET', path: '/', body: null},
  {method: 'POST', path: '/echo', body: 'hello'},
  {method: 'GET', path: '/nope', body: null},
];

session.on('error', (e) => {
  console.log('ERROR ' + e.message);
  process.exit(1);
});

// The guard is cleared before the session closes, so the process leaving on
// its own is the test: no handle was left open behind the session.
const guard = setTimeout(() => {
  console.log('TIMEOUT');
  process.exit(2);
}, 10000);

function step(i) {
  if (i >= plan.length) {
    clearTimeout(guard);
    session.close();
    return;
  }
  const p = plan[i];
  const req = session.request({':method': p.method, ':path': p.path});
  req.setEncoding('utf8');
  let status = 0;
  let body = '';
  req.on('response', (headers) => {
    status = headers[':status'];
  });
  req.on('data', (d) => {
    body += d;
  });
  req.on('end', () => {
    console.log(p.method + ' ' + p.path + ' -> ' + status + ' ' + body);
    step(i + 1);
  });
  req.on('error', (e) => {
    console.log('ERROR ' + e.message);
    process.exit(1);
  });
  if (p.body === null) req.end();
  else req.end(p.body);
}

step(0);
