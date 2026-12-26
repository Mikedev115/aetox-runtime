"""A new checkout, a clean build, an edit and a build: with cmake and through the lane. Windows only.

  python verify/bench/cmake_lane.py AETOX_RT PROJECT main.cpp [--rounds=3] [--edits=5] [--jobs=N] [--ccache]

PROJECT is copied; it is not touched. Every build folder is configured first and
only `cmake --build` is timed: wall time and the CPU time of the whole process tree,
rounds interleaved, the order turned each time. The lane has a cache of its own,
empty at first. --ccache measures that too, with its settings as they come.
"""
import os, re, shutil, statistics as st, sys, tempfile, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from go_lane import run

opt = dict((a[2:].split('=') + ['1'])[:2] for a in sys.argv[1:] if a.startswith('--')); rt, project, file = [a for a in sys.argv[1:] if not a.startswith('--')]
work = tempfile.mkdtemp(prefix='aetox-cmake-bench-'); cache = os.path.join(work, 'cache'); os.mkdir(cache); log = os.path.join(work, 'log'); R = {}; n = 0; copies = 0
env = {**os.environ, 'CC': 'gcc', 'CXX': 'g++', 'LOCALAPPDATA': cache, 'AETOX_CC_LOG': log, 'CCACHE_DIR': os.path.join(work, 'ccache')}
who = {'cmake': (['cmake'], []), 'aetox-rt cmake': ([os.path.abspath(rt), 'cmake'], [])}
if 'ccache' in opt: who['ccache'] = (['cmake'], ['-DCMAKE_C_COMPILER_LAUNCHER=ccache', '-DCMAKE_CXX_COMPILER_LAUNCHER=ccache'])
jobs = ['-j', opt['jobs']] if 'jobs' in opt else []


def checkout(name):
    """A new folder with the sources, configured"""
    global copies; copies += 1; d = os.path.join(work, f'checkout{copies}'); shutil.copytree(project, d, ignore=shutil.ignore_patterns('build*', '.git', 'b0', 'b1', '*.gch', '*.o', '*.exe', '*.d'))
    cmd, more = who[name]; run(cmd + ['-G', 'Ninja', '-DCMAKE_BUILD_TYPE=Debug', '-S', d, '-B', d + '/build'] + more, env=env); time.sleep(1); return d


def build(what, name, d, *more):
    open(log, 'w').close(); r = run(who[name][0] + ['--build', d + '/build', *jobs, *more], env=env)
    if what:
        R.setdefault(what, {}).setdefault(name, []).append(r[:3]); did = {}
        for l in open(log): did[l.split()[0]] = did.get(l.split()[0], 0) + 1
        print(f'{what:28} {name:15} {r[0]:6.2f} s  cpu {r[1]:6.2f}  {did or ""}', flush=True)


def edit(d):
    global n; n += 1; p = os.path.join(d, file); s = re.sub(r'\nint aetox_probe = \d+;\n$', '', open(p, encoding='utf8').read()); open(p, 'w', encoding='utf8', newline='\n').write(s + f'\nint aetox_probe = {n};\n'); time.sleep(.1)


try:
    turn = lambda i: list(who) if i % 2 else list(who)[::-1]; last = {}
    for name in who: last[name] = checkout(name); build('the first build of all', name, last[name])
    for i in range(int(opt.get('rounds', 3))):
        for name in turn(i):
            d = checkout(name); build('a new checkout', name, d)
            if name != 'cmake': build('the same folder, cleaned', name, d, '--clean-first')  # for cmake it is the same work
            shutil.rmtree(last[name], ignore_errors=True); last[name] = d
    for _ in range(2):
        for name in who: edit(last[name]); build(None, name, last[name])
    heads = os.path.join(cache, 'aetox-rt', 'cc', 'heads'); t = time.time(); time.sleep(1)
    while os.path.exists(os.path.join(heads, 'lock')) and time.time() - t < 300: time.sleep(.5)
    print(f'(the head was made in {time.time() - t:.0f} s, behind the work)')
    for i in range(int(opt.get('edits', 5))):
        for name in turn(i): edit(last[name]); build('an edit of ' + file, name, last[name])
finally:
    shutil.rmtree(work, ignore_errors=True)
print()
for what, by in R.items():
    print(what)
    for name, v in by.items(): print(f'  {name:15} wall {st.median(x[0] for x in v):6.2f} s (min {min(x[0] for x in v):5.2f})   cpu {st.median(x[1] for x in v):6.2f} s   peak {st.median(x[2] for x in v):5.0f} MB   n={len(v)}')
