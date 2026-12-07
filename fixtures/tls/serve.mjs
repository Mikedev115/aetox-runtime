// The https half of verify/tls-wire.ps1: a TLS server on a port the OS picks.
//
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-fs=. fixtures\tls\serve.mjs
//
// It prints the port on stdout and closes itself after 20 s, so a forgotten
// process can never hold the port.
import https from 'node:https';
import fs from 'node:fs';

const cert = fs.readFileSync('fixtures/tls/cert.pem', 'utf8');
const key = fs.readFileSync('fixtures/tls/key.pem', 'utf8');

const server = https.createServer({cert, key}, (req, res) => {
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    if (req.url === '/echo') {
      res.end(Buffer.concat(chunks));
      return;
    }
    res.end('hey');
  });
});

server.listen(0, '127.0.0.1', () => {
  console.log('PORT ' + server.address().port);
});

setTimeout(() => {
  server.close(() => process.exit(0));
}, 20000);
