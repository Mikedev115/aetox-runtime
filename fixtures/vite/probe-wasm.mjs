// Does asynchronous WebAssembly compilation settle on this runtime? es-module-
// lexer (which vite's import-analysis waits on for every module) compiles a
// small wasm module at init, and `await init` never returned — this says whether
// the engine or the package is at fault.
const bytes = WebAssembly.validate
  ? new Uint8Array([
      0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
      0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f, // type: () -> i32
      0x03, 0x02, 0x01, 0x00, // func
      0x07, 0x07, 0x01, 0x03, 0x61, 0x6e, 0x73, 0x00, 0x00, // export "ans"
      0x0a, 0x06, 0x01, 0x04, 0x00, 0x41, 0x2a, 0x0b, // code: return 42
    ])
  : new Uint8Array();

console.log("validate:", WebAssembly.validate(bytes));
const m = new WebAssembly.Module(bytes);
console.log("sync Module ok:", WebAssembly.Module.exports(m).length);
const inst = new WebAssembly.Instance(m, {});
console.log("sync Instance ok:", inst.exports.ans());

const t0 = Date.now();
const done = await Promise.race([
  WebAssembly.instantiate(bytes).then((r) => "resolved " + r.instance.exports.ans()),
  new Promise((r) => setTimeout(() => r("timed out after 5s"), 5000)),
]);
console.log("async instantiate:", done, Date.now() - t0, "ms");
process.exit(0);
