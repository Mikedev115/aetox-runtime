// What one vm realm is made of, after `snapshot::create_with` started putting a
// bare context in the startup blob: the global a page sees, and how many realms
// fit in a 64 MB heap.
import vm from "node:vm";
const ctx = vm.createContext({});
const names = vm.runInContext("Object.getOwnPropertyNames(globalThis)", ctx);
console.log("globals:", names.length);
console.log("process:", names.indexOf("process") >= 0, "Buffer:", names.indexOf("Buffer") >= 0, "__aetox:", names.indexOf("__aetox") >= 0);
const keep = [];
for (let i = 0; i < 200; i++) keep.push(vm.createContext({ i: i }));
console.log("contexts:", keep.length);
console.log("heapUsed MB:", (process.memoryUsage().heapUsed / 1048576).toFixed(1));
console.log("still runs:", vm.runInContext("1 + 1", keep[199]));
