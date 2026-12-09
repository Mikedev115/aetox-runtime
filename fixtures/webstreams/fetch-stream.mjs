// A 100 MB response, read as a stream: the memory a job needs must not be a
// function of the size it downloads.
//
// The endpoint is a **separate process** (`node` running this same file with
// `serve`), and that is the whole point of the shape: a server sharing the
// process would be measured too — its socket queue and its per-write buffers
// are memory this fixture is not asking about. With the body produced
// elsewhere, every byte below is the client's.
//
// Three passes over the same endpoint:
//
//   stream 1 MiB   — the baseline: smaller than the sampling noise
//   stream 100 MiB — the same code, 100 times the body
//   whole  100 MiB — `arrayBuffer()`, what a job does when it is *not* reading
//                    a stream; the number these lines exist to separate
//
// `process.memoryUsage().rss` is the OS's resident set (the number node
// reports), sampled after every chunk, with `heapUsed` beside it.
//
//   node fixtures/webstreams/fetch-stream.mjs
//   bin\aetox-rt.exe run --allow-net=127.0.0.1 --allow-run=node \
//       --max-heap=512MB fixtures/webstreams/fetch-stream.mjs
//
// `--max-heap` is a heap *cap*, not a budget: the default 64 MiB is smaller
// than the churn a 100 MiB download produces, whatever the implementation, so
// a run of this size raises it and lets RSS be the number that is judged.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const MiB = 1024 * 1024;
const SMALL = 1 * MiB;
const BIG = 100 * MiB;
const PIECE = 256 * 1024;
const say = (...a) => console.log(a.join(' '));
const bytes = (n) =>
  n >= 1024 * 1024 ? (n / (1024 * 1024)).toFixed(1) + ' MiB' : Math.round(n / 1024) + ' KiB';

// The same bytes everywhere: a rising pattern, so a truncated or reordered
// stream would not add up to the count the fixture checks.
function piece(offset, n) {
  const b = Buffer.allocUnsafe(n);
  for (let i = 0; i < n; i++) b[i] = (offset + i * 7 + ((offset + i) >> 11)) & 0xff;
  return b;
}

if (process.argv[2] === 'serve') {
  // The producer: one piece per turn, so its own queue stays short and the
  // client is what the run measures.
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    const total = Number(url.searchParams.get('bytes') || 0);
    res.statusCode = 200;
    res.setHeader('content-type', 'application/octet-stream');
    res.setHeader('content-length', String(total));
    let sent = 0;
    const pump = () => {
      if (sent >= total) {
        res.end();
        return;
      }
      const n = Math.min(PIECE, total - sent);
      const ok = res.write(piece(sent, n));
      sent += n;
      if (!ok) {
        res.once('drain', pump);
        return;
      }
      setImmediate(pump);
    };
    pump();
  });
  server.listen(0, '127.0.0.1', () => {
    say('PORT ' + server.address().port);
  });
} else {
  // ---- the client half ---------------------------------------------------
  const self = fileURLToPath(import.meta.url);
  const child = spawn('node', [self, 'serve'], { stdio: ['ignore', 'pipe', 'inherit'] });
  const port = await new Promise((resolve, reject) => {
    let buf = '';
    const timer = setTimeout(() => reject(new Error('the server never said PORT')), 10000);
    child.stdout.on('data', (d) => {
      buf += String(d);
      const m = /PORT (\d+)/.exec(buf);
      if (m) {
        clearTimeout(timer);
        resolve(Number(m[1]));
      }
    });
    child.on('error', reject);
  });
  say('server port', port, 'pid', child.pid);

  function peakTracker() {
    const t = { rss: 0, heap: 0, samples: 0 };
    t.sample = () => {
      const m = process.memoryUsage();
      if (m.rss > t.rss) t.rss = m.rss;
      if (m.heapUsed > t.heap) t.heap = m.heapUsed;
      t.samples++;
    };
    return t;
  }

  async function streamRead(url) {
    const t = peakTracker();
    const res = await fetch(url);
    if (!res.ok) throw new Error('fetch failed: ' + res.status);
    t.sample();
    let total = 0;
    let chunks = 0;
    for await (const chunk of res.body) {
      total += chunk.length;
      chunks++;
      t.sample();
    }
    return { total, chunks, rss: t.rss, heap: t.heap };
  }

  async function wholeRead(url) {
    const t = peakTracker();
    const res = await fetch(url);
    t.sample();
    const buf = await res.arrayBuffer();
    t.sample();
    return { total: buf.byteLength, rss: t.rss, heap: t.heap };
  }

  const base = 'http://127.0.0.1:' + port + '/blob?bytes=';
  say('baseline rss', bytes(process.memoryUsage().rss));

  const small = await streamRead(base + SMALL);
  say(
    'stream 1 MiB',
    'bytes=' + small.total,
    'chunks=' + small.chunks,
    'peak rss=' + bytes(small.rss),
    'heap=' + bytes(small.heap)
  );

  const big = await streamRead(base + BIG);
  say(
    'stream 100 MiB',
    'bytes=' + big.total,
    'chunks=' + big.chunks,
    'peak rss=' + bytes(big.rss),
    'heap=' + bytes(big.heap)
  );

  // 100 times the body, the same memory: a fixed budget, not a share of the
  // size. 64 MiB is generous for one chunk in flight plus V8's churn.
  const grew = big.rss - small.rss;
  const budget = 64 * MiB;
  say(
    'stream growth for 99 MiB more',
    bytes(grew),
    grew < budget ? 'FLAT (fixed budget, independent of size)' : 'FAILED (grew with the body)'
  );

  const whole = await wholeRead(base + BIG);
  say(
    'whole 100 MiB',
    'bytes=' + whole.total,
    'peak rss=' + bytes(whole.rss),
    'heap=' + bytes(whole.heap)
  );
  const wholeGrowth = whole.rss - small.rss;
  say(
    'whole growth against the 1 MiB stream',
    bytes(wholeGrowth),
    wholeGrowth > grew + 32 * MiB && wholeGrowth > BIG / 4
      ? 'GREW (holds the body)'
      : 'FAILED (not separated from streaming)'
  );

  const counts = big.total === BIG && small.total === SMALL && whole.total === BIG;
  say('byte counts', counts ? 'match' : 'FAILED');
  child.kill();
  process.exit(counts && grew < budget && wholeGrowth > grew + 32 * MiB ? 0 : 1);
}
