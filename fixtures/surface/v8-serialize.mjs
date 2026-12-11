// `v8.serialize` and `v8.deserialize` are V8's structured clone over V8's own
// wire format, so the bytes are the thing to compare: the same value must turn
// into the same buffer in node and here, and back into the same value.
//
//   node fixtures/surface/v8-serialize.mjs
//   .aetox-rt\z-dev\aetox-rt.exe run --allow-fs=D:\Aetox fixtures\surface\v8-serialize.mjs
//
// Both runtimes print the same lines, so the two outputs can be diffed: a line
// that differs is a wire-format disagreement, not a nit.
import v8 from 'node:v8';

const say = (...a) => console.log(a.join(' '));
const hex = (b) => Buffer.from(b).toString('hex');

// A stable text for a value, so the round trip can be compared without relying
// on how either runtime prints a Map or a Date.
function show(v) {
  if (v === null) return 'null';
  if (v === undefined) return 'undefined';
  const t = typeof v;
  if (t === 'number') return Object.is(v, -0) ? '-0' : String(v);
  if (t === 'bigint') return `${v}n`;
  if (t === 'string') return JSON.stringify(v);
  if (t === 'boolean') return String(v);
  if (v instanceof Date) return `Date(${v.getTime()})`;
  if (v instanceof Map) {
    return `Map(${[...v.entries()].map(([k, x]) => `${show(k)}=>${show(x)}`).join(',')})`;
  }
  if (v instanceof Set) return `Set(${[...v.values()].map(show).join(',')})`;
  if (ArrayBuffer.isView(v)) {
    const u = new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
    return `${v.constructor.name}[${Array.from(u).join(',')}]`;
  }
  if (Array.isArray(v)) return `[${v.map(show).join(',')}]`;
  if (t === 'object') {
    return `{${Object.keys(v)
      .sort()
      .map((k) => `${k}:${show(v[k])}`)
      .join(',')}}`;
  }
  return t;
}

const CASES = [
  ['string', 'hi'],
  ['long string', 'a'.repeat(300)],
  ['number', 42],
  ['negative zero', -0],
  ['bigint', 9007199254740993n],
  ['null', null],
  ['undefined', undefined],
  ['array', [1, 'two', [3], null, true]],
  ['object', { a: 1, b: [1, 2, { c: 'x' }], d: null, e: true }],
  ['map', new Map([[1, 'a'], ['b', 2]])],
  ['set', new Set([1, 2, 3])],
  ['date', new Date(0)],
  ['date later', new Date(1700000000000)],
  ['typed array', new Uint8Array([1, 2, 3, 255])],
  ['nested', { m: new Map([['k', new Date(5)]]), s: new Set(['x']) }],
];

for (const [name, value] of CASES) {
  const bytes = v8.serialize(value);
  const back = v8.deserialize(bytes);
  say('serialize', name, hex(bytes), show(back));
}

// The wire format's version byte, on its own line: it is the one byte of a
// header that a newer V8 moves, and the hex above is read with it in mind.
say('wire version', v8.serialize('hi')[1]);

// ---- bytes the other side wrote ------------------------------------------
// Frames captured from node 22.23.2 (V8 12, wire version 15): a decoder has to
// read what the program it talks to wrote, not only its own output.
{
  const BLOBS = [
    ['string', 'ff0f22026869'],
    ['object', 'ff0f6f22016149022201624103490249046f2201632201787b0124000322016430220165547b04'],
    ['map', 'ff0f3b490222016122016249043a04'],
    ['date', 'ff0f440000000000000000'],
    ['typed array', 'ff0f5c0104010203ff'],
  ];
  for (const [name, h] of BLOBS) {
    try {
      say('node blob', name, show(v8.deserialize(Buffer.from(h, 'hex'))));
    } catch (e) {
      // A tag a newer V8 reassigned: this line says which, instead of the
      // program stopping on data it could not read.
      say('node blob', name, 'unreadable:', e.message);
    }
  }
}

// ---- the classes ---------------------------------------------------------
// `serialize` is `writeHeader` + `writeValue` + `releaseBuffer`; the class must
// produce that same buffer, or one of the two is not the other.
{
  const value = { a: [1, 2, 3], b: new Date(9) };
  const s = new v8.Serializer();
  s.writeHeader();
  s.writeValue(value);
  const bytes = s.releaseBuffer();
  say('class serializer equals serialize', hex(bytes) === hex(v8.serialize(value)), hex(bytes));

  const d = new v8.Deserializer(bytes);
  say('class deserializer header', d.readHeader());
  say('class deserializer value', show(d.readValue()));
}

// Two values after one header: a deserializer walks them in order, which is
// what a caller streaming a list of messages relies on.
{
  const s = new v8.Serializer();
  s.writeHeader();
  s.writeValue('one');
  s.writeValue({ two: 2 });
  const bytes = s.releaseBuffer();
  const d = new v8.Deserializer(bytes);
  d.readHeader();
  say('two values', show(d.readValue()), show(d.readValue()));
}

// Node's other two names for the same pair, which core uses internally.
{
  const s = new v8.DefaultSerializer();
  s.writeHeader();
  s.writeValue('x');
  const d = new v8.DefaultDeserializer(s.releaseBuffer());
  d.readHeader();
  say('default pair', show(d.readValue()));
}

// Releasing twice: the first buffer holds the values, the second is empty.
{
  const s = new v8.Serializer();
  s.writeHeader();
  s.writeValue(1);
  const first = s.releaseBuffer();
  const second = s.releaseBuffer();
  say('release clears', first.length > 0, second.length);
}

// ---- the two ways it can fail --------------------------------------------
// A value with no clone is an error, and so is a buffer V8 did not write.
{
  let threw = false;
  try {
    v8.serialize(() => {});
  } catch {
    threw = true;
  }
  say('function is not cloneable', threw);
}
{
  try {
    v8.deserialize(Buffer.from('junkjunkjunkjunkjunk'));
    say('bad buffer', 'none');
  } catch (e) {
    say('bad buffer', e.message);
  }
}
{
  // Reading past the last value is Node's `Unable to deserialize cloned data.`
  try {
    const d = new v8.Deserializer(v8.serialize('only'));
    d.readHeader();
    d.readValue();
    d.readValue();
    say('past the end', 'none');
  } catch (e) {
    say('past the end', e.message);
  }
}

say('done');
