// Does a child's stdout arrive as bytes? esbuild's protocol is binary frames,
// and a runtime that hands JavaScript a decoded string instead of a Buffer
// corrupts every frame that is not valid UTF-8 — which is most of them — and
// the client waits for a message it can never parse.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-run=* --timeout=15s fixtures\vite\probe-spawn-binary.mjs
//
// Expect isBuffer true and bytes 255,0,65,66,195,40 on both runtimes.
import { spawn } from "node:child_process";

const code = "process.stdout.write(Buffer.from([0xff,0x00,0x41,0x42,0xc3,0x28]));";
const c = spawn("node", ["-e", code], { stdio: ["ignore", "pipe", "pipe"] });

c.stdout.on("data", (d) => {
  console.log("isBuffer " + Buffer.isBuffer(d) + " typeof " + typeof d + " length " + d.length);
  const bytes = Buffer.isBuffer(d) ? Array.from(d) : Array.from(Buffer.from(String(d), "utf8"));
  console.log("bytes " + bytes.join(","));
});
setTimeout(() => {
  console.log("done waiting");
  process.exit(0);
}, 3000);
