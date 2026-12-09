#!/usr/bin/env python3
"""Prewarm/pool numbers: `aetox-rt --host` with AETOX_TIMING=1.

Sends `{"v":0,"op":"prewarm","n":N}`, waits for `{"ev":"prewarmed"}`, then runs
three jobs over the same stdin and reads the `timing isolate` checkpoint each
job printed. The pool is doing its job when job 2 and job 3 each made their
isolate in under 0.2 ms.

    python3 verify/prewarm.py                 # prewarm 2, three jobs
    python3 verify/prewarm.py --no-prewarm    # the same three jobs, no pool
    python3 verify/prewarm.py --n=4 --cap=4

Exit 0 when the line passes, 1 when it does not. Nothing here writes outside
the repo; run it from anywhere.
"""
import json
import os
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.environ.get("AETOX_RTD") or os.path.join(ROOT, "target/release/aetox-rt")
ENTRY = "fixtures/prewarm/job.mjs"
LIMIT_MS = 0.2
JOBS = 3


def arg(name, default):
    for a in sys.argv[1:]:
        if a == name:
            return True
    return default


def opt(name, default):
    for a in sys.argv[1:]:
        if a.startswith(name + "="):
            return a.split("=", 1)[1]
    return default


def send(p, obj):
    p.stdin.write(json.dumps(obj) + "\n")
    p.stdin.flush()


def until(p, want, id=None):
    """Read stdout lines up to and including the event `want`."""
    while True:
        line = p.stdout.readline()
        if not line:
            return None
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if id is not None and ev.get("id") not in (None, id):
            continue
        if ev.get("ev") == want:
            return ev


def main():
    n = 0 if arg("--no-prewarm", False) else int(opt("--n", "2"))
    cap = int(opt("--cap", "4"))
    env = dict(os.environ, AETOX_TIMING="1")
    p = subprocess.Popen(
        [BIN, "--host", "--max-pool=%d" % cap],
        cwd=ROOT,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    if until(p, "ready") is None:
        print("FAIL no ready line (is %s built?)" % BIN)
        print(p.stderr.read())
        return 1

    ready = None
    if n:
        t0 = time.monotonic()
        send(p, {"v": 0, "op": "prewarm", "n": n})
        ready = until(p, "prewarmed")
        prewarm_ms = (time.monotonic() - t0) * 1000.0
        if ready is None:
            print("FAIL no prewarmed answer")
            return 1

    results = []
    for i in range(1, JOBS + 1):
        t0 = time.monotonic()
        send(
            p,
            {
                "v": 0,
                "op": "job.start",
                "id": i,
                "job": {"entry": ENTRY, "cwd": ROOT, "argv": [], "env": {}},
            },
        )
        ev = None
        for want in ("job.result", "job.error", "job.killed"):
            ev = until(p, want, id=i)
            if ev is not None:
                break
        ms = (time.monotonic() - t0) * 1000.0
        ok = bool(ev and ev.get("ev") == "job.result" and ev.get("ok"))
        results.append((i, ok, ms))

    send(p, {"v": 0, "op": "shutdown"})
    try:
        p.wait(timeout=10)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
    err = p.stderr.read()
    if arg("--dump", False):
        sys.stderr.write(err)

    # The checkpoints are cumulative from the job's own start, so the isolate
    # step is `isolate` minus `job-new` — the same subtraction the budget script
    # does. A job prints them in that order, one pair per job.
    iso = []
    prev_job_new = None
    for line in err.splitlines():
        f = line.split()
        if len(f) >= 3 and f[0] == "timing" and f[1] == "job-new":
            prev_job_new = float(f[2])
        elif len(f) >= 3 and f[0] == "timing" and f[1] == "isolate":
            cum = float(f[2])
            iso.append(cum - (prev_job_new or 0.0))

    print("prewarm n=%d cap=%d -> %s" % (n, cap, ("n=%d in %.1f ms" % (ready["n"], prewarm_ms)) if ready else "not sent"))
    print("%-5s %-6s %-10s %-11s %s" % ("job", "ok", "wall ms", "isolate ms", "(cumulative)"))
    for i, ok, ms in results:
        v = iso[i - 1] if i - 1 < len(iso) else float("nan")
        print("%-5d %-6s %-10.2f %-11.3f %s" % (i, "yes" if ok else "NO", ms, v, ""))
    if len(iso) < JOBS:
        print("FAIL saw %d isolate checkpoints, wanted %d" % (len(iso), JOBS))
        print(err)
        return 1

    if not n:
        print("PASS baseline: no prewarm, job 1 isolate %.3f ms" % iso[0])
        return 0

    last = iso[1:]
    good = all(v < LIMIT_MS for v in last) and all(ok for _, ok, _ in results)
    print(
        "%s pool: job 2/3 isolate %s ms (each < %.1f) and every job passed"
        % ("PASS" if good else "FAIL", ", ".join("%.3f" % v for v in last), LIMIT_MS)
    )
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
