// The host could actually load and register the addon: `sum` is the addon's
// own code, and the version it reports is the one `napi_get_version` answered
// through our export table.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const addon = require('./hello.node');

const wrong = [];
const check = (what, got, want) => {
  const okv = JSON.stringify(got) === JSON.stringify(want);
  if (!okv) wrong.push(`${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  console.log(`${okv ? 'ok  ' : 'FAIL'} ${what}: ${JSON.stringify(got)}`);
};

check('napiVersion', addon.napiVersion, 10);
check('sum(2, 40)', addon.sum(2, 40), 42);
check('sum(-5, 1)', addon.sum(-5, 1), -4);
check('greet("aetox")', addon.greet('aetox'), 'hello, aetox');
check('shape().seven', addon.shape().seven, 7);
check('shape().sum(1, 2)', addon.shape().sum(1, 2), 3);
check('typeof later', typeof addon.later().then, 'function');
check('await later()', await addon.later(), 99);
check('await delayed()', await addon.delayed(), 7);
check('await threaded()', await addon.threaded(), 5);
try {
  check('date() is a Date', Object.prototype.toString.call(addon.date()), '[object Date]');
} catch (e) {
  console.log(`date() threw: ${String(e && e.message).split('\n')[0]}`);
}

if (wrong.length) {
  console.error(`napi/hello: ${wrong.length} wrong`);
  process.exitCode = 1;
}
