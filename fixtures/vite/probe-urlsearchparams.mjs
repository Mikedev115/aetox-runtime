// The build stops at `Object.fromEntries(new URLSearchParams(rawQuery))` in
// vite-plugin-svelte, so this is that expression on its own. A hang here is the
// whole build hanging, with a stack that points into the plugin.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --timeout=5s fixtures\vite\probe-urlsearchparams.mjs
const q = new URLSearchParams("svelte&type=style&lang.css");
console.log("1 made: " + q.toString());
console.log("2 size: " + q.size + ", has svelte: " + q.has("svelte"));
console.log("3 get type: " + q.get("type"));
console.log("4 iterator: " + typeof q[Symbol.iterator] + ", entries: " + typeof q.entries);
console.log("5 keys: " + JSON.stringify([...q.keys()]));
console.log("6 values: " + JSON.stringify([...q.values()]));
console.log("7 spread: " + JSON.stringify([...q]));
console.log("8 fromEntries: " + JSON.stringify(Object.fromEntries(q)));
console.log("9 for..of:");
for (const pair of q) console.log("     " + JSON.stringify(pair));
console.log("done");
