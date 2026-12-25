#!/usr/bin/env node
// Starts the aetox-rt of this platform. npm installs the one package of
// optionalDependencies whose os and cpu match, and the binary is in it.
'use strict';
const { spawn } = require('node:child_process');
const path = require('node:path');

const name = `@mikedev115/aetox-runtime-${process.platform}-${process.arch}`;
let dir;
try {
  dir = path.dirname(require.resolve(`${name}/package.json`));
} catch {
  const known = Object.keys(require('../package.json').optionalDependencies);
  console.error(known.includes(name)
    ? `aetox-rt: the package ${name} is missing. Install again without --omit=optional (or --no-optional).`
    : `aetox-rt: there is no build for ${process.platform} ${process.arch}. There is one for: ${known.map((k) => k.split('aetox-runtime-')[1]).join(', ')}.`);
  process.exit(1);
}

const win = process.platform === 'win32';
const child = spawn(path.join(dir, win ? 'aetox-rt.exe' : 'aetox-rt'), process.argv.slice(2), { stdio: 'inherit' });
// Ctrl-C reaches both processes from the terminal: this one stays to give the
// child's answer. The other signals come to this process alone.
process.on('SIGINT', () => {});
if (!win) for (const s of ['SIGTERM', 'SIGHUP']) process.on(s, () => child.kill(s));
child.on('error', (e) => { console.error(`aetox-rt: ${e.message}`); process.exit(1); });
child.on('exit', (code, signal) => {
  if (!signal) process.exit(code);
  process.removeAllListeners(signal);
  process.kill(process.pid, signal);
});
