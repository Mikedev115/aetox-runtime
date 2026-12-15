import http from 'node:http';
import v8 from 'node:v8';

const port = Number(process.argv[2] || 18080);
http.createServer((req, res) => { res.writeHead(200, {'content-type':'text/plain'}); res.end('hello'); })
  .listen(port, '127.0.0.1', () => console.log('LISTENING', port));

function mb(n) {
  return (typeof n === 'number' && Number.isFinite(n)) ? (n / 1048576).toFixed(1) : '0.0';
}

setInterval(() => {
  let m;
  try { m = process.memoryUsage(); } catch { m = {}; }
  let totalHeap = 0;
  try {
    if (v8 && typeof v8.getHeapStatistics === 'function') {
      const h = v8.getHeapStatistics();
      if (h && typeof h.total_heap_size === 'number') totalHeap = h.total_heap_size;
      else if (h && typeof h.totalHeapSize === 'number') totalHeap = h.totalHeapSize;
    }
  } catch { totalHeap = 0; }
  const line = 'mem heapUsed=' + mb(m.heapUsed) +
    ' heapTotal=' + mb(m.heapTotal) +
    ' rss=' + mb(m.rss) +
    ' external=' + mb(m.external) +
    ' arrayBuffers=' + mb(m.arrayBuffers) +
    ' totalHeap=' + mb(totalHeap);
  process.stderr.write(line + '\n');
}, 500);
