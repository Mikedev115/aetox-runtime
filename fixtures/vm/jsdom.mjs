// jsdom on a real DOM: the reason vm exists in this runtime. Run from the
// frontend so jsdom resolves:
//   aetox-rt run --allow-fs=<frontend> --allow-env=* fixtures/vm/jsdom.mjs
import { JSDOM } from 'jsdom';

const dom = new JSDOM('<!doctype html><html><body><div id="x">hi</div></body></html>', {
  runScripts: 'outside-only',
  url: 'https://example.test/',
});
const w = dom.window;
console.log('text:', w.document.getElementById('x').textContent);
console.log('url:', w.location.href);
const out = w.eval('document.body.setAttribute("data-vm", "1"); 6 * 7');
console.log('eval:', out);
console.log('attr:', w.document.body.getAttribute('data-vm'));
if (w.document.getElementById('x').textContent !== 'hi' || out !== 42) {
  throw new Error('jsdom did not run on this vm');
}
