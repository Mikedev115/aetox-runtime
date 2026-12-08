// A job whose promise nobody will ever settle: the loop turns, nothing runs,
// and the only thing that can say why is the wait report. This is the shape of
// the `vite build` stall that ended every run with a timeout and no reason.
//
//   bin\aetox-rt.exe run --allow-fs=D:\Aetox --timeout=15s fixtures\vite\hang-await.mjs
//
// Expect, before the kill: "job has waited 10.0 s with nothing settling", the
// timer count, and "dynamic imports pending: 0".
setTimeout(() => console.log("still alive at 1 s"), 1000);
setTimeout(() => console.log("still alive at 12 s"), 12000);

const never = new Promise(() => {});
console.log("waiting on a promise nothing can settle");
await never;
console.log("unreachable");
