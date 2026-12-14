#!/usr/bin/env python3
"""Samples the peak RSS of a whole process tree (every 2 ms) and the wall time.

  python3 verify/measure.py --out result.json -- cmd arg ...

The command inherits stdout/stderr, so the caller redirects them as usual. The
result file gets JSON:
  {"wall_ms": 12.3, "peak_rss_mb": 41.2, "exit": 0, "samples": 37, "cmd": [...]}

RSS is the sum of VmRSS over the started pid and every descendant (the aetox-rt
front door, the host it spawns, and anything below them). Reading /proc directly, no
subprocess per sample: a 2 ms interval stays cheap even for a short run.
"""
import json
import os
import subprocess
import sys
import time


def children(pid):
    try:
        with open('/proc/%d/task/%d/children' % (pid, pid)) as f:
            return [int(x) for x in f.read().split()]
    except Exception:
        return []


def rss_kb(pid):
    try:
        with open('/proc/%d/status' % pid) as f:
            for line in f:
                if line.startswith('VmRSS:'):
                    return int(line.split()[1])
    except Exception:
        pass
    return 0


def tree(pid, acc):
    acc.add(pid)
    for c in children(pid):
        if c not in acc:
            tree(c, acc)
    return acc


def main(argv):
    if '--out' not in argv or '--' not in argv:
        sys.stderr.write('usage: measure.py --out FILE -- command...\n')
        return 2
    out_path = argv[argv.index('--out') + 1]
    cmd = argv[argv.index('--') + 1:]
    if not cmd:
        sys.stderr.write('measure.py: empty command\n')
        return 2

    t0 = time.monotonic()
    proc = subprocess.Popen(cmd, start_new_session=True)
    peak = 0
    samples = 0
    while True:
        acc = tree(proc.pid, set())
        total = sum(rss_kb(p) for p in acc)
        if total > peak:
            peak = total
        samples += 1
        if proc.poll() is not None:
            break
        time.sleep(0.002)
    wall_ms = (time.monotonic() - t0) * 1000.0
    rc = proc.wait()

    result = {
        'wall_ms': round(wall_ms, 2),
        'peak_rss_mb': round(peak / 1024.0, 2),
        'exit': rc,
        'samples': samples,
        'cmd': cmd,
    }
    tmp = out_path + '.tmp'
    with open(tmp, 'w') as f:
        json.dump(result, f)
        f.write('\n')
    os.replace(tmp, out_path)
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
