// Three granted operations and two refused ones, in that order: the audit file
// this run writes must hold exactly five decisions, three `allow` and two
// `deny` with `rule:""`.
//
// Paths come from argv, not the environment: reading `process.env` is itself an
// `env` decision, and a fixture that asked for its paths that way would spend
// two of its five lines on them.
import fs from "node:fs";
import path from "node:path";

const granted = process.argv[2];
const outside = process.argv[3];
if (!granted || !outside) {
  throw new Error("usage: grants.mjs <granted-dir> <outside-file>");
}

// 1 allow · fs read inside the grant
const inText = fs.readFileSync(path.join(granted, "in.txt"), "utf8");

// 2 allow · fs write inside the grant
fs.writeFileSync(path.join(granted, "out.txt"), "wrote " + inText.trim() + "\n");

// 3 allow · env name that was granted
const seed = process.env.AETOX_AUDIT_SEED;

// 4 deny · fs read outside the grant
let fsDenied = "";
try {
  fs.readFileSync(outside, "utf8");
  fsDenied = "(no error)";
} catch (e) {
  fsDenied = String(e && e.message);
}

// 5 deny · host that was not granted
let netDenied = "";
try {
  await fetch("http://denied.example.test/");
  netDenied = "(no error)";
} catch (e) {
  netDenied = String(e && (e.cause && e.cause.message ? e.cause.message : e.message));
}

console.log("fs-deny:", fsDenied.startsWith("denied: fs ") ? "named" : fsDenied);
console.log("net-deny:", netDenied.startsWith("denied: net ") ? "named" : netDenied);
console.log("env:", seed === undefined ? "undefined" : seed);
