// The `flag` of the calls that write a whole file, and the `flags` of a write
// stream, each on a file that is there and on one that is not. The line says
// what the call answered and what is in the file afterwards: `wx` is what a
// lock file and a "do not overwrite" are made of, so a call that answers `ok`
// where Node answers EEXIST has lost somebody's file.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const FLAGS = [undefined, null, '', 'w', 'wx', 'xw', 'w+', 'wx+', 'a', 'ax', 'a+', 'ax+', 'as', 'r+', 'rs+', 'r', 'zz'];
// Inside the repository, which is what the gates grant, where git does not look.
const dir = fileURLToPath(new URL('../../../.aetox-rt/fs-flags-' + Math.random().toString(36).slice(2), import.meta.url));
fs.mkdirSync(dir, { recursive: true });
const file = path.join(dir, 'f.txt');

const cb = (fn) => (...a) => new Promise((ok, no) => fn(...a, (e) => (e ? no(e) : ok())));
const opt = (flag) => (flag === undefined ? undefined : { flag });

const calls = {
  writeFileSync: async (flag) => fs.writeFileSync(file, 'NEW', opt(flag)),
  writeFile: (flag) => cb(fs.writeFile)(file, 'NEW', opt(flag)),
  'promises.writeFile': (flag) => fs.promises.writeFile(file, 'NEW', opt(flag)),
  appendFileSync: async (flag) => fs.appendFileSync(file, 'NEW', opt(flag)),
  appendFile: (flag) => cb(fs.appendFile)(file, 'NEW', opt(flag)),
  'promises.appendFile': (flag) => fs.promises.appendFile(file, 'NEW', opt(flag)),
  createWriteStream: (flag) => stream(flag, 'NEW'),
  'createWriteStream, no data': (flag) => stream(flag),
};

function stream(flags, data) {
  return new Promise((ok, no) => {
    const s = fs.createWriteStream(file, flags === undefined ? undefined : { flags });
    s.on('error', no);
    s.on('close', ok);
    if (data === undefined) s.end();
    else s.end(data);
  });
}

async function one(name, flag, before, spelled = JSON.stringify(flag)) {
  fs.rmSync(file, { force: true });
  if (before !== null) fs.writeFileSync(file, before);
  let said = 'ok';
  try {
    await Promise.race([
      calls[name](flag),
      new Promise((_, no) => setTimeout(no, 2000, { code: 'never answered' }).unref()),
    ]);
  } catch (e) {
    said = `${e.code}${e.syscall ? ' ' + e.syscall : ''}`;
  }
  const after = fs.existsSync(file) ? JSON.stringify(fs.readFileSync(file, 'utf8')) : 'no file';
  console.log(`${name} ${spelled} on ${before === null ? 'nothing' : 'a file'}: ${said}, ${after}`);
}

for (const name of Object.keys(calls)) {
  for (const flag of FLAGS) {
    await one(name, flag, 'original');
    await one(name, flag, null);
  }
}

// The same flags as numbers: `O_CREAT | O_EXCL` is `wx` spelled out.
const { O_WRONLY, O_RDWR, O_CREAT, O_EXCL, O_TRUNC, O_APPEND } = fs.constants;
const numbers = {
  'CREAT|EXCL|WRONLY': O_CREAT | O_EXCL | O_WRONLY,
  'CREAT|TRUNC|WRONLY': O_CREAT | O_TRUNC | O_WRONLY,
  'CREAT|APPEND|WRONLY': O_CREAT | O_APPEND | O_WRONLY,
  'CREAT|RDWR': O_CREAT | O_RDWR,
  WRONLY: O_WRONLY,
  RDONLY: 0,
};
calls.openSync = async (flag) => {
  const fd = fs.openSync(file, flag);
  try {
    fs.writeSync(fd, 'NEW');
  } finally {
    fs.closeSync(fd);
  }
};
for (const name of ['writeFileSync', 'promises.appendFile', 'createWriteStream', 'openSync']) {
  for (const [spelled, flag] of Object.entries(numbers)) {
    await one(name, flag, 'original', spelled);
    await one(name, flag, null, spelled);
  }
}

// The encoding still counts when a flag stands beside it.
fs.writeFileSync(file, 'e9', { encoding: 'hex', flag: 'w' });
fs.appendFileSync(file, '414243', { encoding: 'hex', flag: 'a' });
console.log('hex', fs.readFileSync(file).toString('hex'));
fs.rmSync(file);
fs.writeFileSync(file, 'e9', { encoding: 'hex', flag: 'wx' });
fs.writeFileSync(file, Buffer.from([0, 255, 128]), { flag: 'a' });
console.log('hex', fs.readFileSync(file).toString('hex'));

// A lock: taken once, refused while it is held, free again after.
const lock = path.join(dir, 'lock');
const take = () => {
  try {
    fs.writeFileSync(lock, 'me', { flag: 'wx' });
    return 'taken';
  } catch (e) {
    return `${e.code} ${e.syscall} ${e.path === lock}`;
  }
};
console.log('lock', take(), '|', take());
fs.unlinkSync(lock);
console.log('lock', take());
const raced = await Promise.allSettled(
  Array.from({ length: 8 }, (_, i) => fs.promises.writeFile(path.join(dir, 'race'), String(i), { flag: 'wx' }))
);
console.log('race', raced.filter((r) => r.status === 'fulfilled').length, 'of 8 took it');

fs.rmSync(dir, { recursive: true, force: true });
