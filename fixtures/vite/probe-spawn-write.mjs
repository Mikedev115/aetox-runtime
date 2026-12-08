// The other half of the pipe: can JavaScript WRITE to a child's stdin? The
// build stalls on esbuild's service, and a service is a request written to
// stdin plus an answer read from stdout — reads are proven, writes are not.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-run=* --timeout=15s fixtures\vite\probe-spawn-write.mjs
//
// Expect "echo 6" and "echo 7" back; nothing back means the write never left.
import { spawn } from "node:child_process";

const code =
  "process.stdin.on('data', (d) => process.stdout.write('echo ' + d.length + '\\n'));" +
  "process.stdin.on('end', () => process.exit(0));";

const c = spawn("node", ["-e", code], { stdio: ["pipe", "pipe", "inherit"] });
c.stdout.on("data", (d) => console.log("stdout: " + d.toString().trim()));
c.stderr.on("data", (d) => console.log("stderr: " + d.toString().trim()));
c.on("exit", (code) => console.log("exit " + code));

c.stdin.write("hello\n");
setTimeout(() => c.stdin.write("second\n"), 400);

setTimeout(() => {
  console.log("done waiting");
  process.exit(0);
}, 4000);
