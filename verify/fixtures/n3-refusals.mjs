// N3, the other half: the names whose backing this runtime does not have. Each
// one must still throw the A1 contract's sentence by name — a name that answers
// `undefined` is worse than a name that says it is not there.
//
//   bin\aetox-rt.exe run -A verify\fixtures\n3-refusals.mjs
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const NAMES = [
  ["child_process", "_forkChild"],
  ["dgram", "_createSocketHandle"],
  ["http", "_connectionListener"],
  ["http2", "performServerHandshake"],
  ["net", "_createServerHandle"],
  ["tls", "createSecurePair"],
  ["v8", "getHeapCodeStatistics"],
  ["v8", "setHeapSnapshotNearHeapLimit"],
];
let failed = 0;
for (const [mod, name] of NAMES) {
  const target = require("node:" + mod)[name];
  if (typeof target !== "function") {
    console.log(`FAIL ${mod}.${name} is ${typeof target}, not a function that throws`);
    failed++;
    continue;
  }
  let message = "";
  try {
    target(0, 0);
  } catch (e) {
    message = String((e && e.message) || e);
  }
  const named = message.indexOf("aetox-rt does not implement '" + mod + "." + name + "'") === 0;
  console.log(`${named ? "PASS" : "FAIL"} ${mod}.${name}: ${message || "(no throw)"}`);
  if (!named) failed++;
}
for (const hook of ["onInit", "onBefore", "onAfter", "onSettled", "createHook"]) {
  let message = "";
  try {
    require("node:v8").promiseHooks[hook](function () {});
  } catch (e) {
    message = String((e && e.message) || e);
  }
  const named = message.indexOf("aetox-rt does not implement 'v8.promiseHooks." + hook + "'") === 0;
  console.log(`${named ? "PASS" : "FAIL"} v8.promiseHooks.${hook}: ${message || "(no throw)"}`);
  if (!named) failed++;
}
console.log(`RESULT: ${failed === 0 ? "all refusals named" : failed + " refusals not named"}`);
process.exitCode = failed === 0 ? 0 : 1;
