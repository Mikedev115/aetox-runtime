"""What an agent's Go calls cost, with `go` and through `aetox-rt go`. Windows only.

  python verify/bench/go_lane.py AETOX_RT PROJECT ./package file.go TestName [--rounds=5] [--once] [--also=OLDER_AETOX_RT]

PROJECT is changed while this runs (one line at the end of file.go) and put back;
give it a clone. Wall time and the CPU time of the whole process tree, from a job
object, rounds interleaved, the order turned each time. The Go build cache is the
ordinary one: both sides fill and use it alike.
--once    edit and test only, never the same again: nothing kept is ever used
--also    a second aetox-rt in the same rounds, to compare two versions
"""
import ctypes as c, os, statistics as st, subprocess as s, sys, time
from ctypes import wintypes as w

k = c.WinDLL('kernel32', use_last_error=True); k.CreateJobObjectW.restype = w.HANDLE
k.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]; k.QueryInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.c_void_p]; k.CloseHandle.argtypes = [w.HANDLE]


def run(a, ok=True, **kw):
    """-> wall seconds, CPU seconds, peak MB, output; of the process and all it starts"""
    j = k.CreateJobObjectW(None, None); t = time.perf_counter(); p = s.Popen(a, stdout=s.PIPE, stderr=s.STDOUT, stdin=s.DEVNULL, **kw)
    if not k.AssignProcessToJobObject(j, int(p._handle)):
        raise SystemExit('no job object')
    out = p.communicate()[0].decode(errors='replace'); wall = time.perf_counter() - t; b = (c.c_int64 * 6)(); l = (c.c_uint64 * 18)()
    k.QueryInformationJobObject(j, 1, b, 48, None); k.QueryInformationJobObject(j, 9, l, 144, None); k.CloseHandle(j)
    if ok and p.returncode:
        raise SystemExit(f'{a} ended with {p.returncode}: {out[-800:]}')
    return wall, (b[0] + b[1]) / 1e7, l[17] / 2**20, out


def main():
    opt = dict((a[2:].split('=', 1) + ['1'])[:2] for a in sys.argv[1:] if a.startswith('--')); rt, project, pkg, file, test = [a for a in sys.argv[1:] if not a.startswith('--')]
    rounds = int(opt.get('rounds', 5)); src = os.path.join(project, file); old = open(src, 'rb').read(); n = int(time.time()); R = {}
    who = {'go': ['go'], 'aetox-rt go': [os.path.abspath(rt), 'go']}
    if 'also' in opt:
        who['the other'] = [os.path.abspath(opt['also']), 'go']

    def edit():
        nonlocal n; n += 1
        with open(src, 'wb') as f:
            f.write(old + f'\nvar aetoxProbe{n} = {n}\nfunc init() {{ if aetoxProbe{n} == 0 {{ println("x") }} }}\n'.encode())

    def add(what, name, r):
        if 'ok' not in r[3]:
            raise SystemExit(r[3])
        R.setdefault(what, {}).setdefault(name, []).append(r[:3])
    try:
        for i in range(rounds + 1):
            for name in (list(who)[i % len(who):] + list(who)[:i % len(who)]):
                go = who[name]; edit(); a = run(go + ['test', '-count=1', '-run', f'^{test}$', pkg], cwd=project); b = None if 'once' in opt else run(go + ['test', '-count=1', '-run', f'^{test}', pkg], cwd=project)
                if i:                                   # the first round fills the caches
                    add('edit, then one test', name, a); b and add('another -run, nothing edited', name, b)
    finally:
        open(src, 'wb').write(old)
    for what, by in R.items():
        print(what)
        for name, v in by.items():
            m = [st.median(x[i] for x in v) for i in range(3)]; print(f'  {name:12} wall {m[0]:6.2f} s (min {min(x[0] for x in v):5.2f})   cpu {m[1]:6.2f} s (min {min(x[1] for x in v):5.2f})   peak {m[2]:5.0f} MB   n={len(v)}')


if __name__ == '__main__':
    main()
