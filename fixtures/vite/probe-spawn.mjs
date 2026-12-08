// Does a child's stdout reach JavaScript? The `vite build` stall is one open
// child process with nothing settling, and esbuild's service talks to vite over
// exactly these pipes — so this is that path on its own, with no vite in it.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --allow-run=* --timeout=15s fixtures\vite\probe-spawn.mjs
//
// Expect both lines, then "exit 0", then "done waiting".
import { spawn } from "node:child_process";

// `process.execPath` is a gap of its own (AetoxUnsupported), and this fixture is
// about the pipes, so the executable is named the way a package names it.
const c = spawn("node", ["-e", "console.log('hello from child'); console.error('err line')"], {
  stdio: ["ignore", "pipe", "pipe"],
});
console.log("spawned pid " + c.pid);

c.stdout.on("data", (d) => console.log("stdout: " + d.toString().trim()));
c.stderr.on("data", (d) => console.log("stderr: " + d.toString().trim()));
c.on("exit", (code) => console.log("exit " + code));
c.on("error", (e) => console.log("error " + e.message));

setTimeout(() => {
  console.log("done waiting");
  process.exit(0);
}, 5000);
