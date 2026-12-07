// Loading a .node file needs its own grant. Without it this is a refusal that
// names the grant — not a crash, and not a module that quietly evaluates to
// nothing.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);

try {
  const addon = require('./hello.node');
  console.log('LOADED', typeof addon.sum);
} catch (e) {
  console.log('DENIED', String(e && e.message ? e.message : e).split('\n')[0]);
}
