// N1 (c): the detached child. It writes its own pid where the test can read it
// and then stays alive, so after the parent's call returns the pidfile says
// whether the tree kill reached it.
import fs from 'node:fs';

const pidfile = process.argv[2];
fs.writeFileSync(pidfile, String(process.pid) + '\n');
setInterval(() => {}, 1000);
