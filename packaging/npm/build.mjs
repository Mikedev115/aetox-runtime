// Makes the npm packages out of the archives of a release: the same binaries,
// not another build.
//
// .github/workflows/npm.yml runs this for every release. By hand:
//
//   gh release download v0.4.0 --dir dist
//   node packaging/npm/build.mjs 0.4.0 dist        writes dist/npm/*.tgz
//   npm publish dist/npm/NAME-0.4.0.tgz --access public     platforms first, aetox-runtime last
//
// The tarballs are written here and not by `npm pack`, because a Windows disk
// has no execute bit and the Linux binary has to have one.
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

const [version, dist = 'dist'] = process.argv.slice(2);
if (!/^\d+\.\d+\.\d+/.test(version ?? '')) throw new Error('usage: node packaging/npm/build.mjs VERSION [DIST]');
const here = path.dirname(fileURLToPath(import.meta.url)), root = path.join(here, '..', '..');
const out = path.join(dist, 'npm'); fs.mkdirSync(out, { recursive: true });
const common = {
  version,
  license: 'MIT',
  author: 'Chayapol Promsawana',
  homepage: 'https://github.com/Mikedev115/aetox-runtime',
  repository: { type: 'git', url: 'git+https://github.com/Mikedev115/aetox-runtime.git' },
  bugs: { url: 'https://github.com/Mikedev115/aetox-runtime/issues' },
};
// Under a scope: npm refuses a new name such as aetox-runtime-win32-x64 as spam.
const PLATFORMS = [
  { name: '@mikedev115/aetox-runtime-win32-x64', archive: `aetox-rt-${version}-windows-x64`, ext: '.zip', os: 'win32', bins: ['aetox-rt.exe', 'esbuild.exe'], title: 'Windows x64' },
  { name: '@mikedev115/aetox-runtime-linux-x64', archive: `aetox-rt-${version}-linux-x64`, ext: '.tar.gz', os: 'linux', libc: ['glibc'], bins: ['aetox-rt', 'esbuild'], title: 'Linux x64' },
];

function header(name, size, mode) {
  const b = Buffer.alloc(512);
  if (Buffer.byteLength(name) > 100) throw new Error(`name too long for tar: ${name}`);
  b.write(name, 0); b.write(mode.toString(8).padStart(7, '0'), 100);
  b.write('0000000', 108); b.write('0000000', 116);
  b.write(size.toString(8).padStart(11, '0'), 124); b.write('00000000000', 136);
  b.write('        ', 148); b.write('0', 156); b.write('ustar\u000000', 257, 'latin1');
  b.write(b.reduce((a, x) => a + x, 0).toString(8).padStart(6, '0') + '\0 ', 148, 'latin1');
  return b;
}

// files: { name: [content, executable] }
function pack(pkg, files) {
  const all = { 'package.json': [Buffer.from(JSON.stringify(pkg, null, 2) + '\n')], ...files }, parts = [];
  for (const [name, [data, x]] of Object.entries(all)) {
    parts.push(header(`package/${name}`, data.length, x ? 0o755 : 0o644), data, Buffer.alloc((512 - (data.length % 512)) % 512));
  }
  const tgz = path.join(out, `${pkg.name.replace('@mikedev115/', '')}-${version}.tgz`);
  fs.writeFileSync(tgz, gzipSync(Buffer.concat([...parts, Buffer.alloc(1024)]), { level: 9 }));
  console.log(`${tgz}  ${(fs.statSync(tgz).size / 1e6).toFixed(1)} MB`);
}

const text = (f) => [Buffer.from(fs.readFileSync(f, 'utf8').replace(/\r\n/g, '\n'))];
for (const p of PLATFORMS) {
  const archive = path.join(dist, p.archive + p.ext), bytes = fs.readFileSync(archive);
  const want = fs.readFileSync(`${archive}.sha256`, 'utf8').trim().split(/\s+/)[0];
  if (createHash('sha256').update(bytes).digest('hex') !== want) throw new Error(`${archive} does not match its .sha256`);
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'aetox-npm-'));
  try {
    // The tar of Windows reads a zip; GNU tar does not.
    if (process.platform === 'win32') execFileSync(path.join(process.env.SystemRoot, 'System32', 'tar.exe'), ['-xf', path.resolve(archive), '-C', tmp]);
    else if (p.ext === '.zip') {
      // 1 is a warning: PowerShell writes the paths of a zip with backslashes, and unzip mends them.
      const r = spawnSync('unzip', ['-q', path.resolve(archive), '-d', tmp], { stdio: ['ignore', 'inherit', 'inherit'] });
      if (r.error || r.status > 1) throw r.error ?? new Error(`unzip ${archive}: exit ${r.status}`);
    }
    else execFileSync('tar', ['-xzf', path.resolve(archive), '-C', tmp]);
    const at = (f) => path.join(tmp, p.archive, f);
    const files = Object.fromEntries(p.bins.map((b) => [b, [fs.readFileSync(at(b)), true]]));
    pack({
      name: p.name, description: `The ${p.title} binary of aetox-runtime.`, ...common,
      os: [p.os], cpu: ['x64'], ...(p.libc && { libc: p.libc }), preferUnplugged: true,
    }, { ...files, LICENSE: text(at('LICENSE')), NOTICE: text(at('NOTICE')), 'README.md': [Buffer.from(`# ${p.name}\n\nThe ${p.title} binary of [aetox-runtime](https://www.npmjs.com/package/aetox-runtime). Install that one.\n`)] });
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}
pack({
  name: 'aetox-runtime',
  description: 'Runs what an AI agent runs, with less waiting: JavaScript, TypeScript, Python, Go and Rust.',
  keywords: ['runtime', 'javascript', 'typescript', 'python', 'agent', 'ai', 'mcp', 'sandbox', 'test-runner'],
  ...common,
  bin: { 'aetox-rt': 'bin/aetox-rt.js' },
  engines: { node: '>=18' },
  optionalDependencies: Object.fromEntries(PLATFORMS.map((p) => [p.name, version])),
}, { 'bin/aetox-rt.js': [text(path.join(here, 'aetox-rt.js'))[0], true], LICENSE: text(path.join(root, 'LICENSE')), 'README.md': text(path.join(here, 'README.md')) });
