// Which shapes of package entry load at all? Each of these is a different
// answer a loader has to give: an ESM-only package, a CJS package with an
// `exports` map, one file inside a package, and the same package by bare name.
const cases = [
  ["rollup", "package, esm dist via main"],
  ["postcss", "package, export condition import->mjs"],
  ["vite/dist/node/index.js", "file path inside a package"],
  ["@sveltejs/vite-plugin-svelte", "package, exports map"],
];
for (const [spec, why] of cases) {
  try {
    const m = await import(spec);
    console.log("OK   ", spec, "-", why, "- keys", Object.keys(m).slice(0, 4).join(","));
  } catch (e) {
    console.log("THREW", spec, "-", why, "-", String(e && e.message).split("\n")[0]);
    if (e && e.file) console.log("     file:", e.file, e.line, e.col);
  }
}
