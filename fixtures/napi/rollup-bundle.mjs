// rollup's whole pipeline, not just the parser: resolve, load, parse, transform
// and generate a bundle in memory. It goes through much more of the addon —
// string handling, buffers, classes and the hash the chunker uses — so it is
// the check that the Node-API surface is real and not just wide.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const rollup = require('D:/Aetox/Aetox/desktop/frontend/node_modules/rollup/dist/rollup.js');

const root = process.argv[2] ?? 'entry';
const plugin = {
  name: 'virtual',
  resolveId(id) {
    return id === root || id === './dep.js' ? id : null;
  },
  load(id) {
    if (id === root) return "import { two } from './dep.js';\nexport const one = 1;\nexport const three = one + two;\n";
    if (id === './dep.js') return 'export const two = 2;\n';
    return null;
  },
};

try {
  const bundle = await rollup.rollup({ input: root, plugins: [plugin] });
  const { output } = await bundle.generate({ format: 'es' });
  const code = output[0].code;
  console.log(`rollup ${rollup.VERSION} chunks=${output.length} bytes=${code.length}`);
  console.log(code.trim());
} catch (e) {
  console.log('THREW', String(e && e.message).split('\n')[0]);
  console.log(String(e && e.stack).split('\n').slice(0, 8).join('\n'));
  process.exitCode = 1;
}
