// Threads, their ports, and a socket that says all it has to say.
const w = require('worker_threads'), net = require('net')
if (w.isMainThread) {
  const { port1, port2 } = new w.MessageChannel()
  const k = new w.Worker(__filename, { workerData: { p: port2 }, transferList: [port2] })
  for (let i = 0; i < 3; i++) {
    const sab = new SharedArrayBuffer(8)
    k.postMessage({ sab, i })
    console.log(Atomics.wait(new Int32Array(sab), 0, 0, 5000), w.receiveMessageOnPort(port1))
  }
  k.terminate()
  const c = new w.MessageChannel()
  c.port1.on('message', (m) => { console.log('p1', m); c.port1.close() })
  c.port1.on('close', () => { console.log('closed'); socket() })
  c.port2.on('message', (m) => { console.log('p2', m); c.port2.postMessage('back') })
  c.port1.postMessage('go')
} else {
  w.parentPort.on('message', async (m) => {
    const v = new Int32Array(m.sab)
    w.workerData.p.postMessage({ i: m.i, a: await Promise.resolve(1) })
    Atomics.add(v, 0, 1)
    Atomics.notify(v, 0)
  })
}
// The client ends first; the server's megabyte still arrives whole.
let over = false
function socket() {
  const s = net.createServer((k) => { k.end(Buffer.alloc(1 << 20)); s.close(() => (over = true)) }).listen(0, () => {
    let n = 0
    const c = net.connect(s.address().port, () => c.end())
    c.on('data', (d) => (n += d.length)).on('end', () => console.log('end', n)).on('close', () => console.log('close', n))
    process.on('exit', () => console.log('server closed', over))
  })
}
