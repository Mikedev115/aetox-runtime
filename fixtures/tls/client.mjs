// The client half of verify/tls-wire.ps1: one verified GET against a server
// whose CA is fixtures/tls/ca.pem.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\tls\client.mjs <port>
import https from 'node:https';
import fs from 'node:fs';

const port = Number(process.argv[2]);
const ca = fs.readFileSync('fixtures/tls/ca.pem', 'utf8');

const req = https.get({host: '127.0.0.1', port, path: '/hey', ca}, (res) => {
  const chunks = [];
  res.on('data', (c) => chunks.push(c));
  res.on('end', () => {
    console.log('STATUS ' + res.statusCode);
    console.log('BODY ' + Buffer.concat(chunks).toString('utf8'));
  });
});
req.on('error', (e) => {
  console.log('ERROR ' + e.message);
  process.exitCode = 1;
});
