console.log("cwd", process.cwd());
const t0 = Date.now();
for (const spec of ["D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/cli.js", "../Aetox/desktop/frontend/node_modules/vite/dist/node/cli.js"]) {
  try {
    const m = await import(spec);
    console.log("OK", spec, Date.now() - t0, "keys", Object.keys(m).length);
  } catch (e) {
    console.log("THREW", spec, String(e && e.message).split("\n")[0]);
  }
}
console.log("end");
