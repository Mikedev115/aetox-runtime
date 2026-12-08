// A job that cannot finish on its own, so the only way out is the host
// stopping it. What matters is what the host says when it does: the line below
// is the one the stack has to name, and `--timeout=2s` is the whole test.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --timeout=2s fixtures\vite\hang-loop.mjs
//
// Expect stderr to carry "at <anonymous> (...hang-loop.mjs:10:" and the job to
// end with a `job.killed` event instead of silence.
const until = Date.now() + 600000;
console.log("entered the loop");
while (Date.now() < until) {
  // busy on purpose: a loop that awaits a timer would let the host stop it
  // between turns, and this is about the case where nothing gets a turn.
}
console.log("unreachable");
