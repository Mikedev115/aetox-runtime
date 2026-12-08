// Four cluster workers sharing one port, twenty requests answered, and at
// least two distinct workers among the answers.
//
//   node fixtures\worker_threads\cluster.mjs
//   .\bin\aetox-rt.exe run --allow-net=127.0.0.1 fixtures\worker_threads\cluster.mjs
//
// Worker identity is printed as `cluster.worker.id`: that is the identity Node
// makes unique per fork, and it is the one that stays comparable here.
import cluster from 'node:cluster';
import http from 'node:http';

const PORT = 38231;
const FORKS = 4;
const REQUESTS = 20;

if (cluster.isPrimary) {
  const seen = new Set();
  let online = 0;
  let listening = 0;

  cluster.on('online', () => {
    online += 1;
  });
  cluster.on('listening', () => {
    listening += 1;
    if (listening === FORKS) start();
  });

  for (let i = 0; i < FORKS; i++) cluster.fork();

  function start() {
    console.log('online', online);
    console.log('listening', listening);
    let answered = 0;
    for (let i = 0; i < REQUESTS; i++) {
      const req = http.get({ host: '127.0.0.1', port: PORT, path: '/?i=' + i }, (res) => {
        let body = '';
        res.setEncoding('utf8');
        res.on('data', (c) => {
          body += c;
        });
        res.on('end', () => {
          seen.add(body.trim());
          answered += 1;
          if (answered === REQUESTS) finish();
        });
      });
      req.on('error', (e) => {
        console.log('request failed', e.message);
        process.exitCode = 1;
        answered += 1;
        if (answered === REQUESTS) finish();
      });
    }
  }

  function finish() {
    console.log('answered', REQUESTS);
    // How many distinct workers answered is not stable across runs (or across
    // implementations of the accept loop), so the printed line is the claim
    // the fixture is making: at least two of them did. The count itself goes
    // to stderr, where a reader can see it without it being compared.
    console.error('workers seen', seen.size);
    console.log('at least two', seen.size >= 2);
    const live = Object.keys(cluster.workers).map((k) => cluster.workers[k]);
    let exited = 0;
    cluster.on('exit', () => {
      exited += 1;
      if (exited === live.length) console.log('exited', exited);
    });
    for (const w of live) w.kill();
  }
} else {
  http
    .createServer((req, res) => {
      res.writeHead(200, { 'content-type': 'text/plain' });
      res.end(String(cluster.worker.id));
    })
    .listen(PORT, '127.0.0.1');
}
