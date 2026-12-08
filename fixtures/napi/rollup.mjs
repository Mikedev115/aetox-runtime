// The Node-API smoke: rollup's platform package is a `.node` addon, so a
// bundle that comes out of this file proves the addon loaded *and* ran.
// Run from the frontend so node_modules resolves:
//   aetox-rt run --allow-fs=<frontend> --allow-native=* fixtures/napi/rollup.mjs
import { rollup } from 'rollup';

const bundle = await rollup({
  input: 'entry.js',
  plugins: [
    {
      name: 'virtual',
      resolveId: (id) => id,
      load: (id) => (id === 'entry.js' ? 'export default 6 * 7;' : null),
    },
  ],
});
const out = await bundle.generate({ format: 'esm' });
const code = out.output[0].code.trim();
console.log('rollup:', code);
// rollup does not constant-fold, so the proof is the bundle it emitted from
// the virtual module — which means the addon loaded and the plugin ran.
if (!code.includes('6 * 7') || !code.includes('export')) {
  throw new Error('rollup produced the wrong bundle: ' + code);
}
