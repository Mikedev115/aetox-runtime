console.log("start", process.argv.join(" "));
const m = await import("./probe-dep.mjs");
console.log("loaded", JSON.stringify(m));
console.log("done");
