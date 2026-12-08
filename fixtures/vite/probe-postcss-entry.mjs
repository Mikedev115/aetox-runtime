// Which entry does the loader pick for a bare specifier, and can each form be
// loaded at all? `postcss` is the package that answers both: its "." export
// condition is ESM under `import` and CommonJS under `require`.
const dir = process.cwd() + "/node_modules/postcss/lib/";
for (const f of ["postcss.mjs", "postcss.js"]) {
  try {
    const m = await import(dir + f);
    console.log("OK", f, "keys", Object.keys(m).length, "default", typeof m.default);
  } catch (e) {
    console.log("THREW", f, String(e && e.message).split("\n")[0]);
  }
}
try {
  const m = await import("postcss");
  console.log("bare OK", Object.keys(m).length, typeof (m.default ?? m));
} catch (e) {
  console.log("bare THREW", String(e && e.message).split("\n")[0]);
}
