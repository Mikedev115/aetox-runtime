// One megabyte down the child's stdin. esbuild's service speaks in long binary
// frames, and a pipe that loses or stalls on a large write is a build that waits
// forever with the child still open — the exact shape the wait report found.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-run=* --timeout=20s fixtures\vite\probe-spawn-big.mjs
//
// Expect "total 1048576" back from the child, on both runtimes.
import { spawn } from "node:child_process";

const code =
  "let n = 0;" +
  "process.stdin.on('data', (d) => { n += d.length; });" +
  "process.stdin.on('end', () => process.stdout.write('total ' + n + '\\n'));";

const c = spawn("node", ["-e", code], { stdio: ["pipe", "pipe", "pipe"] });
c.stdout.on("data", (d) => console.log("stdout: " + d.toString().trim()));
c.stderr.on("data", (d) => console.log("stderr: " + d.toString().trim()));
c.on("exit", (n) => console.log("exit " + n));

const mb = Buffer.alloc(1024 * 1024, 0x41);
c.stdin.write(mb, () => console.log("write callback fired for 1 MB"));
setTimeout(() => c.stdin.end(), 1500);

setTimeout(() => {
  console.log("done waiting");
  process.exit(0);
}, 6000);
