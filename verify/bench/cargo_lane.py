"""An edit and a build, an edit and a test, a new checkout: with cargo and through the lane. Windows only.

  python verify/bench/cargo_lane.py AETOX_RT PROJECT src/file.rs [--rounds=5] [--new]

PROJECT is changed while this runs (a constant at the end of the file) and put
back. Each side has a target folder of its own, target-bench-*, taken away at the
end. --new also builds into empty ones. RUSTUP_TOOLCHAIN picks the toolchain.
"""
import os, shutil, statistics as st, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from go_lane import run

opt = dict((a[2:].split('=') + ['1'])[:2] for a in sys.argv[1:] if a.startswith('--')); rt, d, file = [a for a in sys.argv[1:] if not a.startswith('--')]
src = os.path.join(d, file); old = open(src, 'rb').read(); n = 0; R = {}; who = {'cargo': ['cargo'], 'aetox-rt cargo': [os.path.abspath(rt), 'cargo']}
target = lambda name: os.path.abspath(os.path.join(d, 'target-bench-' + name.split()[0])); go = lambda name, *a: run(who[name] + list(a), cwd=d, env={**os.environ, 'CARGO_TARGET_DIR': target(name)})
add = lambda what, name, r: R.setdefault(what, {}).setdefault(name, []).append(r[:3])
try:
    for name in who:
        go(name, 'build'); go(name, 'test')
    for i in range(int(opt.get('rounds', 5))):
        for name in (list(who) if i % 2 else list(who)[::-1]):
            for verb in ('build', 'test'):
                n += 1; open(src, 'wb').write(old + f'\npub const AETOX_PROBE: u32 = {n};\n'.encode()); add(f'edit, then cargo {verb}', name, go(name, verb))
    for i in range(3 if 'new' in opt else 0):
        for name in who:
            shutil.rmtree(target(name)); add('a new checkout, cargo build', name, go(name, 'build'))
finally:
    open(src, 'wb').write(old); [shutil.rmtree(target(x), ignore_errors=True) for x in who]
for what, by in R.items():
    print(what)
    for name, v in by.items():
        print(f'  {name:15} wall {st.median(x[0] for x in v):6.2f} s (min {min(x[0] for x in v):5.2f})   cpu {st.median(x[1] for x in v):6.2f} s   peak {st.median(x[2] for x in v):5.0f} MB   n={len(v)}')
