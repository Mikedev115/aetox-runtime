"""Startup bench: median wall time of N cold runs per runtime, same machine, same file."""
import os, statistics, subprocess, sys, time

ROOT = r"D:\Aetox\aetox-runtime"
SCR = os.path.dirname(os.path.abspath(__file__))
N = int(sys.argv[1]) if len(sys.argv) > 1 else 30

hello_js = os.path.join(SCR, "hello.mjs")
hello_ts = os.path.join(SCR, "hello.ts")
with open(hello_js, "w") as f:
    f.write("console.log('hi')\n")
with open(hello_ts, "w") as f:
    f.write("const n: number = 1;\nconsole.log('hi', n)\n")

rt = {
    "aetox-rt": [os.path.join(ROOT, "bin", "aetox-rt.exe"), "run"],
    "node": [os.path.join(ROOT, ".tools", "node", "bin", "node.exe") if os.path.exists(os.path.join(ROOT, ".tools", "node", "bin", "node.exe")) else "node"],
    "bun": [os.path.join(ROOT, ".tools", "bun", "bun-windows-x64", "bun.exe")],
    "deno": [os.path.join(ROOT, ".tools", "deno", "deno.exe"), "run", "-q"],
}
rt["node"] = ["node"]

def measure(cmd):
    ts = []
    for i in range(N + 3):
        t = time.perf_counter()
        p = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        dt = (time.perf_counter() - t) * 1000
        if p.returncode != 0:
            return f"exit {p.returncode}: {p.stderr[:200]!r}"
        if i >= 3:
            ts.append(dt)
    ts.sort()
    return f"median {statistics.median(ts):7.1f} ms  p10 {ts[len(ts)//10]:7.1f}  p90 {ts[len(ts)*9//10]:7.1f}"

for label, f in (("hello.mjs", hello_js), ("hello.ts", hello_ts)):
    for name, base in rt.items():
        if name == "node" and f.endswith(".ts"):
            cmd = base + ["--experimental-strip-types", "--no-warnings", f]
        else:
            cmd = base + [f]
        print(f"{label:10} {name:9} {measure(cmd)}", flush=True)
