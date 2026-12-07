// The Node surface a package graph reaches for before anything else:
// events, stream, util, os, async_hooks, module. Every line prints one fact,
// so the same file run on Node and on this runtime can be compared byte for
// byte — which is what verify/check.sh does for F3-F5 already.
import { EventEmitter, once, on } from 'node:events';
import { Readable, Writable, Transform, PassThrough, promises as streamPromises } from 'node:stream';
import util from 'node:util';
import os from 'node:os';
import { AsyncLocalStorage } from 'node:async_hooks';
import { builtinModules, isBuiltin, createRequire } from 'node:module';

let n = 0;
const ok = (what, got, want) => {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) {
    console.log(`FAIL ${++n} ${what}: got ${g} want ${w}`);
    process.exitCode = 1;
    return;
  }
  console.log(`ok ${++n} ${what} ${g}`);
};

// ---- events --------------------------------------------------------------
{
  const e = new EventEmitter();
  const seen = [];
  const h = (v) => seen.push(v);
  e.on('a', h);
  e.once('a', (v) => seen.push('once:' + v));
  e.emit('a', 1);
  e.emit('a', 2);
  ok('events order and once', seen, [1, 'once:1', 2]);
  ok('events listenerCount', e.listenerCount('a'), 1);
  ok('events listeners unwraps once', e.listeners('a').length, 1);
  e.removeListener('a', h);
  ok('events after remove', e.listenerCount('a'), 0);
  ok('events eventNames', e.eventNames(), []);
}

{
  const e = new EventEmitter();
  queueMicrotask(() => e.emit('ready', 'x'));
  const [v] = await once(e, 'ready');
  ok('events once() promise', v, 'x');
}

{
  // `on()` ends on the signal, not on 'close': Node's iterator hangs without
  // one, so the fixture sends one and compares what comes back.
  const e = new EventEmitter();
  const ac = new AbortController();
  const it = on(e, 'tick', { signal: ac.signal });
  setTimeout(() => e.emit('tick', 1), 0);
  setTimeout(() => e.emit('tick', 2), 0);
  setTimeout(() => ac.abort(), 10);
  const got = [];
  let name = null;
  try {
    for await (const v of it) got.push(v);
  } catch (err) {
    name = err.name;
  }
  ok('events on() iterator', got, [[1], [2]]);
  ok('events on() abort', name, 'AbortError');
}

{
  const e = new EventEmitter();
  const order = [];
  e.on('newListener', (name) => order.push('new:' + name));
  e.on('removeListener', (name) => order.push('del:' + name));
  const h = () => {};
  e.on('z', h);
  e.removeListener('z', h);
  // Node does not announce the listener that is being registered as the
  // registrar: 'newListener' is wired before the hook exists.
  ok('events newListener/removeListener', order, ['new:removeListener', 'new:z', 'del:z']);
}

{
  const e = new EventEmitter();
  const seen = [];
  e.on(EventEmitter.errorMonitor, (err) => seen.push('monitor:' + err.message));
  e.on('error', (err) => seen.push('handler:' + err.message));
  e.emit('error', new Error('x'));
  ok('events errorMonitor first', seen, ['monitor:x', 'handler:x']);
}

{
  const e = new EventEmitter();
  let threw = null;
  try {
    e.emit('error', new Error('lonely'));
  } catch (err) {
    threw = err.message;
  }
  ok('events unhandled error throws', threw, 'lonely');
}

{
  const e = new EventEmitter();
  const order = [];
  e.on('p', () => order.push('on'));
  e.prependListener('p', () => order.push('prepend'));
  e.emit('p');
  e.removeAllListeners('p');
  ok('events prepend and removeAll', [order, e.listenerCount('p')], [['prepend', 'on'], 0]);
}

{
  const e = new EventEmitter({ captureRejections: true });
  const p = once(e, 'error');
  e.on('job', async () => {
    throw new Error('boom');
  });
  e.emit('job');
  const [err] = await p;
  ok('events captureRejections', err.message, 'boom');
}

// ---- stream --------------------------------------------------------------
{
  const chunks = [];
  await new Promise((resolve, reject) => {
    Readable.from([1, 2, 3])
      .pipe(
        new Transform({
          objectMode: true,
          transform(c, enc, cb) {
            cb(null, c * 2);
          },
        })
      )
      .pipe(
        new Writable({
          objectMode: true,
          write(c, enc, cb) {
            chunks.push(c);
            cb();
          },
        })
      )
      .on('finish', resolve)
      .on('error', reject);
  });
  ok('stream transform pipeline', chunks, [2, 4, 6]);
}

{
  const out = [];
  await new Promise((resolve) => {
    const r = new Readable({ objectMode: true });
    r.push('a');
    r.push('b');
    r.push(null);
    const w = new Writable({
      objectMode: true,
      write(c, enc, cb) {
        out.push(c);
        cb();
      },
    });
    r.pipe(w);
    w.on('finish', resolve);
  });
  ok('stream push and pipe', out, ['a', 'b']);
}

{
  const buf = [];
  await streamPromises.pipeline(
    Readable.from(['hello ', 'world']),
    new PassThrough(),
    new Writable({
      write(c, enc, cb) {
        buf.push(Buffer.from(c).toString());
        cb();
      },
    })
  );
  ok('stream pipeline joined', buf.join(''), 'hello world');
}

{
  // Backpressure: a slow writer makes write() return false, and 'drain' comes
  // when the buffer empties.
  const slow = new Writable({
    highWaterMark: 2,
    write(c, enc, cb) {
      setTimeout(cb, 1);
    },
  });
  const first = slow.write('abcd');
  let drained = false;
  slow.on('drain', () => {
    drained = true;
  });
  await new Promise((r) => setTimeout(r, 20));
  ok('stream backpressure write=false', first, false);
  ok('stream drain fired', drained, true);
}

{
  const web = Readable.toWeb(Readable.from(['x', 'y']));
  const reader = web.getReader();
  const got = [];
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    got.push(Buffer.from(value).toString());
  }
  ok('stream toWeb reader', got, ['x', 'y']);
}

// ---- util ----------------------------------------------------------------
ok('util.format', util.format('%s=%d', 'a', 3), 'a=3');
ok('util.inspect array', util.inspect([1, 'a']), "[ 1, 'a' ]");
ok('util.types.isDate', util.types.isDate(new Date()), true);
ok('util.types.isPromise', util.types.isPromise(Promise.resolve()), true);
ok('util.isDeepStrictEqual', util.isDeepStrictEqual({ a: [1, { b: 2 }] }, { a: [1, { b: 2 }] }), true);
ok('util.isDeepStrictEqual neg', util.isDeepStrictEqual({ a: 1 }, { a: '1' }), false);
{
  const read = util.promisify((x, cb) => setTimeout(() => cb(null, x + 1), 0));
  ok('util.promisify', await read(1), 2);
}
{
  const back = util.callbackify(async () => 7);
  const v = await new Promise((resolve) => back((err, x) => resolve(err || x)));
  ok('util.callbackify', v, 7);
}
{
  const parsed = util.parseArgs({
    args: ['--name', 'aetox', '-v', 'file.ts'],
    options: { name: { type: 'string', short: 'n' }, verbose: { type: 'boolean', short: 'v' } },
    allowPositionals: true,
  });
  ok('util.parseArgs', parsed, { values: { name: 'aetox', verbose: true }, positionals: ['file.ts'] });
}

// ---- os ------------------------------------------------------------------
ok('os.platform', os.platform(), process.platform);
ok('os.EOL', os.EOL, process.platform === 'win32' ? '\r\n' : '\n');
ok('os.arch kind', typeof os.arch(), 'string');
ok('os.cpus non-empty', os.cpus().length > 0, true);
ok('os.totalmem positive', os.totalmem() > 0, true);
ok('os.homedir absolute', os.homedir().length > 0, true);
ok('os.endianness', os.endianness(), 'LE');

// ---- async_hooks ---------------------------------------------------------
{
  const als = new AsyncLocalStorage();
  const seen = [];
  await new Promise((resolve) => {
    als.run('req-1', () => {
      setTimeout(() => {
        seen.push(als.getStore());
        resolve();
      }, 1);
    });
  });
  ok('async_hooks store across a timer', seen, ['req-1']);
  ok('async_hooks store outside run', als.getStore(), undefined);
}

// ---- module --------------------------------------------------------------
ok('module.isBuiltin events', isBuiltin('node:events'), true);
ok('module.isBuiltin nope', isBuiltin('nope'), false);
ok('module.builtinModules has stream', builtinModules.includes('stream'), true);
{
  const req = createRequire(import.meta.url);
  const ev = req('node:events');
  ok('module.createRequire node:events', typeof ev.EventEmitter, 'function');
  const u = req('util');
  ok('module.createRequire util', typeof u.promisify, 'function');
}
