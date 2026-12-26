// A command line that the system finds too long: what a program is told of it.
const cp = require('child_process');
const args = ['-e', '0', 'x'.repeat(200000)];
const say = (what, e) => console.log(what, e && [e.code, e.errno, e.syscall === 'spawn' || e.syscall === 'spawnSync ' + process.execPath, e.message.replaceAll(process.execPath, 'EXE'), e.path === process.execPath, e.spawnargs && e.spawnargs.length].join(' '));
const r = cp.spawnSync(process.execPath, args); say('spawnSync', r.error); console.log(r.status, r.signal, r.pid);
for (const f of ['execFileSync', 'spawn', 'execFile']) try { cp[f](process.execPath, args); console.log(f, 'started'); } catch (e) { say(f, e); }
try { cp.execSync('echo ' + 'y'.repeat(200000), { stdio: 'pipe' }); console.log('execSync started'); } catch (e) { console.log('execSync', e.code); }
cp.spawn(process.execPath, ['-e', '0']).on('close', (c) => console.log('the next one', c));
