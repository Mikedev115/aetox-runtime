"""A project's tests and type check, with its own tools and with aetox-rt. Windows only.

  python verify/bench/js_lane.py AETOX_RT PROJECT... [--rounds=3] [--one=src/a.test.ts] [--check]

Each PROJECT has a node_modules with vitest. vitest names the files; aetox-rt
runs the same ones, and the verdicts are compared file by file: a run that is
fast because it did not run the tests shows here. Wall and CPU time of the whole
process tree. Give it clones: both tools write caches into the project.
--one     only this file: what an agent runs after an edit
--check   the type check instead of the tests: the project's own, and aetox-rt check,
          after an edit and with nothing kept from before (the first check). One
          round of each comes first and is not counted: whoever runs first pays
          for reading node_modules from the disk
"""
import json, os, re, shutil, statistics as st, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from go_lane import run

opt = dict((a[2:].split('=') + ['1'])[:2] for a in sys.argv[1:] if a.startswith('--')); rt, *projects = [a for a in sys.argv[1:] if not a.startswith('--')]
rt = os.path.abspath(rt); rounds = int(opt.get('rounds', 3)); say = lambda s: print(s.encode('ascii', 'replace').decode(), flush=True)
line = lambda n, v: say(f'  {n:26} wall {st.median(x[0] for x in v):6.1f} s   cpu {st.median(x[1] for x in v):6.1f} s   peak {st.median(x[2] for x in v):6.0f} MB   n={len(v)}')


def tests(d):
    out = os.path.abspath('vitest-verdicts.json'); one = [opt['one']] if 'one' in opt else []; A, B, V, R, why = [], [], {}, {}, {}; name = lambda p: os.path.relpath(p, d).replace('\\', '/').lower()
    for i in range(rounds):
        A.append(run(['node', 'node_modules/vitest/vitest.mjs', 'run', '--reporter=json', '--outputFile=' + out, *one], cwd=d, ok=False))
        V = {name(t['name']): t['status'] == 'passed' for t in json.load(open(out, encoding='utf8'))['testResults']}; os.remove(out)
        b = run([rt, 'test', *sorted(V)], cwd=d, ok=False); B.append(b); R = {}
        for l in b[3].splitlines():
            if '"ev":"test"' in l:
                j = json.loads(l); k = j['file'].replace('\\', '/').lower(); R[k] = j['ok']; why[k] = f"{j.get('code', '')}: {j.get('message', '')}"
    say(f'{os.path.basename(os.path.abspath(d))}: {len(V)} files, vitest passes {sum(V.values())}, the same verdict for {sum(R.get(k) == v for k, v in V.items())}')
    line('vitest', A); line('aetox-rt test', B)
    for k, v in V.items():
        if R.get(k) != v:
            say(f'    differs: {k}: {re.sub(chr(10), " ", why.get(k, "no answer"))[:150]}')


def check(d):
    svelte = os.path.isdir(os.path.join(d, 'node_modules/svelte-check')); own = ['node', 'node_modules/svelte-check/bin/svelte-check', '--tsconfig', './tsconfig.json', '--output', 'machine'] if svelte else ['node', 'node_modules/typescript/bin/tsc', '--noEmit', '--pretty', 'false']
    src = next(os.path.join(a, x) for a, _, b in os.walk(os.path.join(d, 'src')) for x in sorted(b) if x.endswith('.ts') and '.test.' not in x and not x.endswith('.d.ts')); old = open(src, 'rb').read(); A, B, first = [], [], []
    forget = lambda: [shutil.rmtree(os.path.join(d, x), ignore_errors=True) for x in ('.aetox-rt/tmp/check', '.svelte-check', '.svelte-kit/.svelte-check')]
    try:
        for i in range(rounds + 1):
            forget(); c = run([rt, 'check', '.'], cwd=d, ok=False)
            open(src, 'wb').write(old + f'\nexport const aetoxProbe{i}: number = "no"\n'.encode()); a = run(own, cwd=d, ok=False); b = run([rt, 'check', '.'], cwd=d, ok=False)
            n = int(re.findall(r'(\d+) ERRORS', a[3])[-1]) if svelte else len(re.findall(r'error TS\d+', a[3])); m = json.loads([l for l in b[3].splitlines() if '"ev":"check"' in l][-1])['errors']
            if n != m or n < 1:
                raise SystemExit(f'{d}: its own tool finds {n} errors, aetox-rt check {m}')
            if i:
                A.append(a); B.append(b); first.append(c)
    finally:
        open(src, 'wb').write(old)
    say(f'{os.path.basename(os.path.abspath(d))}: type check after an edit, the same number of errors'); line(own[1].split('/')[-1] + ' as it is run', A); line('aetox-rt check', B); line('aetox-rt check, the first', first)


for p in projects:
    (check if 'check' in opt else tests)(p)
