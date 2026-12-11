"""Startup bench — median wall time of N runs per runtime, one file, one machine.

    python -I verify/bench/startup.py 30
    python -I verify/bench/startup.py 30 --allow-noisy   # a build is running: direction only

hello.mjs and hello.ts are written into .aetox-rt/bench/ (gitignored), never
beside this script, so a stray fixture cannot be committed by accident.

N runs follow 3 warmups. Each runtime prints one line with median, p10, p90 and
N (brief §3: those four, always). Then the two ratios the scoreboard reads
(K5, F26):

    RATIO hello.mjs aetox-rt/bun 1.07
    RATIO hello.mjs aetox-rt/node 2.40

Every aetox-rt invocation passes --json (decision D1): today it is the event
stream, once raw stdout lands it is the only flag that still gives it, and it
reproduces today's bytes exactly — so the same command is right on both sides
of the merge. JSON is built into the argv below; nothing omits it.

A live cargo/rustc/go/link process makes the numbers invalid (brief §3), so the
run stops and exits 1. --allow-noisy is the operator saying "I know, give me the
direction" — it labels the run instead of refusing it, and no gate uses it.

Exit 1 if a runtime cannot run the file, if a runtime the ratio needs is
missing, or if a builder is alive and --allow-noisy was not given.
"""

import hashlib
import os
import statistics
import subprocess
import sys
import time

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
BENCH = os.path.join(ROOT, ".aetox-rt", "bench")
WARMUP = 3

# D1: the flag that keeps aetox-rt's stdout parseable before and after raw
# output lands. Named once so no invocation in this file can forget it.
JSON = ["--json"]


def exe(*parts):
    return os.path.join(ROOT, *parts)


def cli(argv):
    """(N, allow_noisy, rtd override) from the command line."""
    n, noisy, rtd = 30, False, None
    positional = []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--allow-noisy":
            noisy = True
        elif a == "--rtd" and i + 1 < len(argv):
            i += 1
            rtd = argv[i]
        else:
            positional.append(a)
        i += 1
    if positional:
        try:
            n = int(positional[0])
        except ValueError:
            print("usage: startup.py [N] [--allow-noisy] [--rtd PATH]", flush=True)
            raise SystemExit(2)
    if n < 1:
        print("usage: startup.py [N] — N must be >= 1", flush=True)
        raise SystemExit(2)
    return n, noisy, rtd


# What makes a process a build. A go.exe whose command line carries one of
# these is compiling; `go run ./cmd/modelmux`, the editor's long-lived server,
# is not, and must not stop a benchmark from measuring.
GO_BUILD_MATCH = r"""(?i)\bgo(\.exe)?"?\s+(build|test|vet|install|generate)(\s|$)"""


def builder_processes():
    """Names of any cargo/rustc/link process, or a go.exe running a build verb; None if the probe failed."""
    shell = "pwsh"
    cmd = ("Get-Process cargo,rustc,link -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }; "
           "Get-CimInstance Win32_Process -Filter \"Name='go.exe'\" -ErrorAction SilentlyContinue | "
           "Where-Object { $_.CommandLine -and $_.CommandLine -match '" + GO_BUILD_MATCH + "' } | "
           "ForEach-Object { 'go' }")
    for candidate in (shell, "powershell"):
        try:
            p = subprocess.run([candidate, "-NoProfile", "-Command", cmd],
                               capture_output=True, text=True, timeout=120)
        except (FileNotFoundError, subprocess.TimeoutExpired):
            continue
        return [line.strip() for line in p.stdout.splitlines() if line.strip()]
    return None


def git_head():
    try:
        p = subprocess.run(["git", "-C", ROOT, "rev-parse", "HEAD"],
                           capture_output=True, text=True, timeout=60)
        return p.stdout.strip() or "unknown"
    except Exception:
        return "unknown"


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def runtimes(rtd):
    bun = exe(".tools", "bun", "bun-windows-x64", "bun.exe")
    deno = exe(".tools", "deno", "deno.exe")
    aetox = rtd or exe("bin", "aetox-rt.exe")
    return {
        "aetox-rt": [aetox, "run"] + JSON,
        "node": ["node"],
        "bun": [bun],
        "deno": [deno, "run", "-q"],
    }


def command(name, base, target):
    if name == "node" and target.endswith(".ts"):
        return base + ["--experimental-strip-types", "--no-warnings", target]
    return base + [target]


def measure(cmd):
    """("ok", median, p10, p90) in ms, or ("fail", exit code, first stderr line)."""
    samples = []
    for i in range(N + WARMUP):
        t = time.perf_counter()
        p = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        ms = (time.perf_counter() - t) * 1000.0
        if p.returncode != 0:
            first = p.stderr.decode("utf-8", "replace").strip().splitlines()
            return "fail", p.returncode, (first[0] if first else "")[:300]
        if i >= WARMUP:
            samples.append(ms)
    samples.sort()
    return ("ok",
            statistics.median(samples),
            samples[len(samples) // 10],
            samples[(len(samples) * 9) // 10])


def main():
    global N
    N, allow_noisy, rtd = cli(sys.argv[1:])

    os.makedirs(BENCH, exist_ok=True)
    hello_js = os.path.join(BENCH, "hello.mjs")
    hello_ts = os.path.join(BENCH, "hello.ts")
    with open(hello_js, "w", encoding="utf-8", newline="\n") as f:
        f.write("console.log('hi')\n")
    with open(hello_ts, "w", encoding="utf-8", newline="\n") as f:
        f.write("const n: number = 1;\nconsole.log('hi', n)\n")

    print("commit " + git_head(), flush=True)
    print("root " + ROOT, flush=True)
    print("N=%d warmup=%d" % (N, WARMUP), flush=True)

    specs = runtimes(rtd)
    aetox = specs["aetox-rt"][0]
    if os.path.exists(aetox):
        print("aetox-rt " + aetox, flush=True)
        print("aetox-rt sha256 " + sha256(aetox), flush=True)
    print("aetox-rt argv: run " + " ".join(JSON) + " <file>", flush=True)

    alive = builder_processes()
    if alive is None:
        print("builders probe FAILED (could not run PowerShell)", flush=True)
        return 1
    print("builders alive: " + (", ".join(alive) if alive else "(none)"), flush=True)
    if alive and not allow_noisy:
        print("FAIL: cargo/rustc/go/link is running; this run is not a number "
              "(re-run with --allow-noisy for a direction-only number)", flush=True)
        return 1
    if alive:
        print("WARNING: noisy — direction only; a build was running during this measurement", flush=True)

    failed = 0
    ratios = []
    for label, target in (("hello.mjs", hello_js), ("hello.ts", hello_ts)):
        medians = {}
        for name, base in specs.items():
            binary = base[0]
            if os.path.isabs(binary) and not os.path.exists(binary):
                print("%-10s %-9s FAIL missing %s" % (label, name, binary), flush=True)
                failed += 1
                continue
            got = measure(command(name, base, target))
            if got[0] == "fail":
                print("%-10s %-9s FAIL exit %d: %s" % (label, name, got[1], got[2]), flush=True)
                failed += 1
                continue
            _, median, p10, p90 = got
            medians[name] = median
            print("%-10s %-9s median %7.1f ms  p10 %7.1f  p90 %7.1f  N=%d"
                  % (label, name, median, p10, p90, N), flush=True)
        for other in ("node", "bun"):
            if "aetox-rt" in medians and other in medians and medians[other] > 0:
                ratio = medians["aetox-rt"] / medians[other]
                ratios.append((label, "aetox-rt/" + other, ratio))
                print("RATIO %-10s aetox-rt/%-4s %.2f" % (label, other, ratio), flush=True)

    if failed:
        print("FAIL: %d runtime(s) could not run the file" % failed, flush=True)
        return 1
    if len(ratios) != 4:
        print("FAIL: expected 4 ratios, got %d" % len(ratios), flush=True)
        return 1
    print("PASS: startup measured for %d runtimes on 2 files" % len(specs), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
