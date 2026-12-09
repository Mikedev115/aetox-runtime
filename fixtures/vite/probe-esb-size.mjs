// How big a request does the esbuild service answer? The build stops on
// `src/lib/locales/th.ts` (655,861 B of Thai) after `en.ts` (699,574 B) got
// through, so this walks a ladder of valid sources through
// `esbuild.transform`, ASCII first and then Thai, and prints each answer.
// A size that never comes back is the limit, and which of the two stalls says
// whether it is the bytes on the way out or the bytes on the way back.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-env=* --allow-run=* \
//     --allow-native=<frontend>\node_modules --max-heap=4096 --timeout=120s \
//     fixtures\vite\probe-esb-size.mjs [thai]
import { createRequire } from "node:module";

const root = "D:/Aetox/Aetox/desktop/frontend";
const esbuild = createRequire(root + "/package.json")("esbuild");
const thai = process.argv[2] === "thai";

const sizes = [100000, 200000, 300000, 400000, 500000, 700000, 1000000];

function source(bytes) {
  const parts = [];
  let n = 0;
  while (n < bytes) {
    const line = thai
      ? "const ข้อความ_" + parts.length + " = 'สวัสดีครับ ยินดีต้อนรับสู่ระบบ';\n"
      : "export const value_" + parts.length + " = (a: number, b: number): number => a + b + 1;\n";
    parts.push(line);
    n += Buffer.byteLength(line, "utf8");
  }
  return parts.join("").slice(0, bytes);
}

for (const sourcemap of [false, true]) {
  for (const n of sizes) {
    const code = source(n);
    const t = Date.now();
    process.stderr.write(
      "transform " + n + " B (" + Buffer.byteLength(code, "utf8") + " utf8), sourcemap " +
      sourcemap + " ... "
    );
    try {
      const r = await esbuild.transform(code, {
        loader: "ts",
        sourcemap,
        sourcefile: "probe.ts",
        target: "es2020",
      });
      process.stderr.write("ok " + (Date.now() - t) + " ms, out " + r.code.length + " B\n");
    } catch (e) {
      process.stderr.write("failed: " + String(e && e.message).split("\n")[0] + "\n");
    }
  }
}
esbuild.stop();
process.exit(0);
