// vm's entry points, against the answers Node 22 gives for the same script.
// Run: aetox-rt run fixtures/vm/basic.mjs
import vm from 'node:vm';

const sandbox = { x: 1 };
const ctx = vm.createContext(sandbox);
console.log('runInContext:', vm.runInContext('x = x + 41; x', ctx));
console.log('sandbox x:', sandbox.x);
console.log('isContext:', vm.isContext(ctx));
const s = new vm.Script('y * 2');
console.log('Script:', s.runInNewContext({ y: 21 }));
console.log('this context:', vm.runInThisContext('6 * 7'));

function otherRealm() {
  return vm.runInNewContext('({ value: 7, twice: function () { return 14; } })', {});
}
const other = otherRealm();
console.log('object from realm:', other.value, other.twice());
