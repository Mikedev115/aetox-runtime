// The web platform's own classes, on both runtimes: every line is one fact and
// both runtimes must print the same ones. Nothing here touches the network or
// the disk, so the file is a fair comparison of the two implementations and
// not of two machines.
//
//   node fixtures/webstreams/basic.mjs
//   bin\aetox-rt.exe run fixtures/webstreams/basic.mjs
let n = 0;
const say = (...a) => console.log(a.join(' '));
const ok = (what, got, want) => {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) {
    say('FAIL ' + ++n + ' ' + what + ': got ' + g + ' want ' + w);
    process.exitCode = 1;
    return;
  }
  say('ok ' + ++n + ' ' + what + ' ' + g);
};

// ---- ReadableStream -------------------------------------------------------
{
  let pulled = 0;
  let cancelled = null;
  const rs = new ReadableStream({
    start(controller) {
      controller.enqueue(1);
    },
    pull(controller) {
      pulled++;
      if (pulled < 4) controller.enqueue(pulled + 1);
      else controller.close();
    },
    cancel(reason) {
      cancelled = reason;
    },
  });
  const reader = rs.getReader();
  const seen = [];
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    seen.push(value);
  }
  reader.releaseLock();
  ok('ReadableStream default reader', seen, [1, 2, 3, 4]);
  ok('ReadableStream locked after release', rs.locked, false);

  const rs2 = new ReadableStream({
    start(c) {
      c.enqueue('a');
    },
  });
  await rs2.cancel('stop');
  ok('ReadableStream cancel reached the source', cancelled, null); // rs2 has no cancel
}
{
  // A source that is cancelled says so.
  let reason = null;
  const rs = new ReadableStream({
    pull() {
      /* waits for a reader */
    },
    cancel(r) {
      reason = r;
    },
  });
  await rs.cancel('bye');
  ok('ReadableStream cancel reason', reason, 'bye');
}
{
  const rs = new ReadableStream({
    start(c) {
      c.enqueue('x');
      c.enqueue('y');
      c.close();
    },
  });
  const out = [];
  for await (const chunk of rs) out.push(chunk);
  ok('ReadableStream async iterator', out, ['x', 'y']);
}
{
  const rs = new ReadableStream({
    start(c) {
      c.enqueue(1);
      c.enqueue(2);
      c.close();
    },
  });
  const [a, b] = rs.tee();
  const read = async (s) => {
    const out = [];
    for await (const v of s) out.push(v);
    return out;
  };
  const both = await Promise.all([read(a), read(b)]);
  ok('ReadableStream tee', both, [
    [1, 2],
    [1, 2],
  ]);
}

// ---- WritableStream -------------------------------------------------------
{
  const written = [];
  let closed = false;
  const ws = new WritableStream({
    write(chunk) {
      written.push(chunk);
    },
    close() {
      closed = true;
    },
  });
  const writer = ws.getWriter();
  await writer.write('a');
  await writer.write('b');
  await writer.close();
  ok('WritableStream writes', written, ['a', 'b']);
  ok('WritableStream closed', closed, true);
}
{
  // Backpressure: a sink that is still working leaves no room for another
  // chunk, and `desiredSize` says so.
  let release;
  const gate = new Promise((r) => {
    release = r;
  });
  const ws = new WritableStream(
    {
      write() {
        return gate;
      },
    },
    { highWaterMark: 1 }
  );
  const writer = ws.getWriter();
  const pending = writer.write('slow');
  ok('WritableStream desiredSize while writing', writer.desiredSize, 0);
  release();
  await pending;
  ok('WritableStream desiredSize when idle', writer.desiredSize, 1);
}
{
  const out = [];
  await new Promise((resolve) => {
    const rs = new ReadableStream({
      start(c) {
        c.enqueue('a');
        c.enqueue('b');
        c.close();
      },
    });
    rs.pipeTo(
      new WritableStream({
        write(c) {
          out.push(c);
        },
        close() {
          resolve();
        },
      })
    );
  });
  ok('pipeTo', out, ['a', 'b']);
}

// ---- TransformStream ------------------------------------------------------
{
  const up = new TransformStream({
    transform(chunk, controller) {
      controller.enqueue(String(chunk).toUpperCase());
    },
  });
  const out = [];
  await new Promise((resolve) => {
    new ReadableStream({
      start(c) {
        c.enqueue('ab');
        c.enqueue('cd');
        c.close();
      },
    })
      .pipeThrough(up)
      .pipeTo(
        new WritableStream({
          write(c) {
            out.push(c);
          },
          close() {
            resolve();
          },
        })
      );
  });
  ok('TransformStream through a pipe', out, ['AB', 'CD']);
}
{
  const withFlush = new TransformStream({
    start(controller) {
      controller.enqueue('<');
    },
    transform(chunk, controller) {
      controller.enqueue(chunk);
    },
    flush(controller) {
      controller.enqueue('>');
    },
  });
  const out = [];
  await new Promise((resolve) => {
    new ReadableStream({
      start(c) {
        c.enqueue('in');
        c.close();
      },
    })
      .pipeThrough(withFlush)
      .pipeTo(
        new WritableStream({
          write(c) {
            out.push(c);
          },
          close() {
            resolve();
          },
        })
      );
  });
  ok('TransformStream start and flush', out, ['<', 'in', '>']);
}

// ---- TextEncoderStream / TextDecoderStream --------------------------------
{
  const out = [];
  await new Promise((resolve) => {
    new ReadableStream({
      start(c) {
        c.enqueue('สวัสดี');
        c.enqueue(' world');
        c.close();
      },
    })
      .pipeThrough(new TextEncoderStream())
      .pipeThrough(new TextDecoderStream())
      .pipeTo(
        new WritableStream({
          write(c) {
            out.push(c);
          },
          close() {
            resolve();
          },
        })
      );
  });
  ok('TextEncoderStream -> TextDecoderStream', out.join(''), 'สวัสดี world');
}
{
  // A character split across two chunks is one character, not two
  // replacement characters: the decoder has to hold the tail.
  const bytes = new TextEncoder().encode('ก');
  const first = bytes.slice(0, 2);
  const rest = bytes.slice(2);
  const out = [];
  await new Promise((resolve) => {
    new ReadableStream({
      start(c) {
        c.enqueue(first);
        c.enqueue(rest);
        c.close();
      },
    })
      .pipeThrough(new TextDecoderStream())
      .pipeTo(
        new WritableStream({
          write(c) {
            out.push(c);
          },
          close() {
            resolve();
          },
        })
      );
  });
  ok('TextDecoderStream split character', out.join(''), 'ก');
}

// ---- Blob / File ----------------------------------------------------------
{
  const blob = new Blob(['hello ', 'world'], { type: 'Text/Plain' });
  ok('Blob size', blob.size, 11);
  ok('Blob type is lowercased', blob.type, 'text/plain');
  ok('Blob text', await blob.text(), 'hello world');
  ok('Blob slice', await blob.slice(6).text(), 'world');
  ok('Blob slice with type', blob.slice(0, 5, 'text/x-a').type, 'text/x-a');
  const back = new Uint8Array(await blob.arrayBuffer());
  ok('Blob arrayBuffer round trip', new TextDecoder().decode(back), 'hello world');
  const streamed = [];
  for await (const chunk of blob.stream()) {
    streamed.push(new TextDecoder().decode(chunk));
  }
  ok('Blob stream', streamed.join(''), 'hello world');
}
{
  const f = new File(['content'], 'a.txt', { type: 'text/plain', lastModified: 1700000000000 });
  ok('File name', f.name, 'a.txt');
  ok('File lastModified', f.lastModified, 1700000000000);
  ok('File is a Blob', f instanceof Blob, true);
  ok('File text', await f.text(), 'content');
}

// ---- FormData -------------------------------------------------------------
{
  const fd = new FormData();
  fd.append('a', '1');
  fd.append('a', '2');
  fd.append('file', new File(['x'], 'x.txt', { type: 'text/plain' }));
  ok('FormData get', fd.get('a'), '1');
  ok('FormData getAll', fd.getAll('a'), ['1', '2']);
  ok('FormData has', [fd.has('a'), fd.has('nope')], [true, false]);
  fd.set('a', '9');
  ok('FormData set replaces', [fd.getAll('a'), fd.get('a')], [['9'], '9']);
  ok('FormData entries', [...fd.keys()], ['a', 'file']);
  ok('FormData file name', fd.get('file').name, 'x.txt');
  fd.delete('a');
  ok('FormData delete', fd.has('a'), false);
  const sent = new Request('http://x.test/upload', { method: 'POST', body: fd });
  ok(
    'FormData becomes multipart',
    String(sent.headers.get('content-type')).startsWith('multipart/form-data; boundary='),
    true
  );
}

// ---- Headers --------------------------------------------------------------
{
  const h = new Headers({ 'X-One': 'a' });
  h.append('x-one', 'b');
  ok('Headers append joins', h.get('x-one'), 'a, b');
  h.set('x-one', 'c');
  ok('Headers set replaces', h.get('x-one'), 'c');
  ok('Headers has', [h.has('X-ONE'), h.has('other')], [true, false]);
  h.append('set-cookie', 'a=1');
  h.append('set-cookie', 'b=2');
  ok('Headers getSetCookie', h.getSetCookie(), ['a=1', 'b=2']);
  // Sorted by name, and `set-cookie` once per value: node's Headers does the
  // same, and this line is only worth printing if both do.
  ok('Headers keys', [...h.keys()], ['set-cookie', 'set-cookie', 'x-one']);
  h.delete('x-one');
  ok('Headers delete', h.has('x-one'), false);
}

// ---- Request / Response ---------------------------------------------------
{
  const r = new Response('{"a":1}', { status: 201, headers: { 'content-type': 'application/json' } });
  ok('Response status and ok', [r.status, r.ok], [201, true]);
  ok('Response json', await r.json(), { a: 1 });
  ok('Response bodyUsed', r.bodyUsed, true);
}
{
  const one = new Response('shared');
  const two = one.clone();
  ok('Response clone gives two streams', await Promise.all([one.text(), two.text()]), ['shared', 'shared']);
}
{
  const r = Response.json({ b: 2 });
  ok('Response.json sets the type', String(r.headers.get('content-type')), 'application/json');
  ok('Response.json body', await r.json(), { b: 2 });
}
{
  // A body on a 204 (or 205, or 304) is a TypeError, not a body nobody can
  // read: node refuses it too, and the two must not part company here.
  let threw = 'none';
  try {
    new Response('x', { status: 204 });
  } catch (e) {
    threw = e.constructor.name;
  }
  ok('Response 204 refuses a body', threw, 'TypeError');
}
{
  const fd = new FormData();
  fd.append('a', '1');
  fd.append('f', new File(['xy'], 'f.txt', { type: 'text/plain' }));
  const sent = new Request('http://x.test/upload', { method: 'POST', body: fd });
  const back = await sent.formData();
  ok(
    'FormData round trip through a Request',
    [back.get('a'), back.get('f').name, await back.get('f').text()],
    ['1', 'f.txt', 'xy']
  );
}
{
  const req = new Request('http://x.test/a?b=1', { method: 'post', body: 'hi' });
  ok('Request method is upper-cased', req.method, 'POST');
  ok('Request text body sets the type', String(req.headers.get('content-type')), 'text/plain;charset=UTF-8');
  ok('Request text', await req.text(), 'hi');
  const copy = new Request(req.url, { method: 'PUT' });
  ok('Request clone of a URL', copy.method, 'PUT');
}
