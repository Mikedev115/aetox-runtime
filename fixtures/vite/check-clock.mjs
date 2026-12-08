// Does this runtime's clock mean what a Node program thinks it means?
//
// `performance.timeOrigin + performance.now()` must land on `Date.now()`, and a
// 200 ms sleep must move `performance.now()`, `hrtime` and `Date.now()` by the
// same amount. The Vite build log said `ready in 567469 ms` inside a job that
// lived 45 s, so one of these three is off by a factor of 1000 or an origin.
//
// Runs on node and on aetox-rt unchanged; both must print the same verdict.
import { performance } from "node:perf_hooks";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (what, cond, detail) => {
  console.log((cond ? "ok   " : "FAIL ") + what + (detail ? "  " + detail : ""));
  if (!cond) failed++;
};

const p0 = performance.now();
const h0 = process.hrtime.bigint();
const d0 = Date.now();
const origin = performance.timeOrigin;

await sleep(200);

const p = performance.now() - p0;
const h = Number(process.hrtime.bigint() - h0) / 1e6;
const d = Date.now() - d0;

check("performance.now moved ~200 ms", p > 150 && p < 400, "perf=" + p.toFixed(2) + "ms");
check("hrtime moved ~200 ms", h > 150 && h < 400, "hrtime=" + h.toFixed(2) + "ms");
check("Date.now moved ~200 ms", d > 150 && d < 400, "date=" + d.toFixed(2) + "ms");
check("perf and hrtime agree", Math.abs(p - h) < 5, "diff=" + (p - h).toFixed(3) + "ms");
check("perf and Date agree", Math.abs(p - d) < 20, "diff=" + (p - d).toFixed(3) + "ms");

// The identity Node guarantees: the origin is the real epoch, so the two add up
// to the wall clock. A `now()` in microseconds breaks this by five orders of
// magnitude, which is exactly what a Vite timing would then print.
const skew = origin + performance.now() - Date.now();
check("timeOrigin + now() == Date.now()", Math.abs(skew) < 1000, "skew=" + skew.toFixed(1) + "ms");
check("timeOrigin is the epoch", origin > 1.6e12 && origin < 2.2e12, "origin=" + origin.toFixed(0));

// `uptime` is the same clock in seconds and must not disagree with them either.
const up = process.uptime() * 1000;
check("uptime is in seconds", up > 1 && up < 60 * 60 * 1000, "uptime=" + up.toFixed(1) + "ms");

console.log(failed ? "clock: " + failed + " FAILED" : "clock: all checks passed");
process.exit(failed ? 1 : 0);
