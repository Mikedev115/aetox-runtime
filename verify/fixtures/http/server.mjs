import http from 'node:http';
const port = Number(process.argv[2] || 18080);
http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/plain'}); res.end('hello'); })
  .listen(port, '127.0.0.1', () => console.log('LISTENING', port));
