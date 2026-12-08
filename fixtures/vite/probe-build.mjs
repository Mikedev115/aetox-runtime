process.on("unhandledRejection", (e) => console.log("UR:", e && e.message));
const t0 = Date.now();
try {
  const vite = await import("D:/Aetox/Aetox/desktop/frontend/node_modules/vite/dist/node/index.js");
  console.log("vite loaded", vite.version, Date.now() - t0, "ms");
  const res = await vite.build({ logLevel: "info", root: "D:/Aetox/Aetox/desktop/frontend" });
  console.log("build done", Date.now() - t0, "ms");
} catch (e) {
  console.log("BUILD THREW:", String(e && e.message).split("\n").slice(0, 3).join(" | "));
  console.log(String(e && e.stack).split("\n").slice(0, 25).join("\n"));
  // An esbuild service child is still alive on this path; Node would leave it
  // to be killed at exit, and this runtime would keep waiting on its pipes.
  process.exit(1);
}
