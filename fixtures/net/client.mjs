// The client side of the wire test: GET http://127.0.0.1:<port>/hey and print
// the body, or POST a body to /echo and print what comes back.
//
//   aetox-rt run --allow-net=127.0.0.1 <this file> <port> [echo-body]
import http from 'node:http';

const port = Number(process.argv[2]);
const body = process.argv[3];

const req = body === undefined
  ? http.get({host: '127.0.0.1', port: port, path: '/hey'}, onResponse)
  : http.request({host: '127.0.0.1', port: port, path: '/echo', method: 'POST',
      headers: {'content-type': 'text/plain'}}, onResponse);

function onResponse(res) {
  const chunks = [];
  res.on('data', (c) => chunks.push(c));
  res.on('end', () => {
    console.log('STATUS ' + res.statusCode);
    console.log('LENGTH ' + String(res.headers['x-body-length'] || ''));
    console.log('TE ' + String(res.headers['x-request-transfer-encoding'] || ''));
    console.log('BODY ' + Buffer.concat(chunks).toString('utf8'));
    process.exit(0);
  });
}

req.on('error', (e) => {
  console.log('ERROR ' + e.message);
  process.exit(1);
});

if (body !== undefined) req.end(body);

setTimeout(() => {
  console.log('TIMEOUT');
  process.exit(2);
}, 10000);
