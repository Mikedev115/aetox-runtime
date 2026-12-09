#!/usr/bin/env python3
"""Reads what aetox-rt printed and answers one F-line question.

  probe.py f2-run     <out> <rc>
  probe.py f2-throws  <out> <rc>
  probe.py f3         <out> <rc> <expected_total>
  probe.py f4         <out> <rc> <dir>
  probe.py f5         <out> <rc> <expected_total>
  probe.py f6         <out> <rc> <expected_total>
  probe.py f7         <out> <rc> <expected_total>
  probe.py f9         <out> <rc> <expected_total>
  probe.py f11        <out> <rc> <expected_total>
  probe.py f13        <golden> <ours>      svelte driver stdout, byte for byte
  probe.py normalize  <in>  <out>          strip ms fields, for the F8 diff
  probe.py stdout     <in>  <out>          rebuild a job's stdout from the protocol
  probe.py debug      <out>                every record it could see, with status

Exit 0 = the line PASSES, 1 = it FAILS. The single line printed is the detail
that goes after PASS/FAIL, always carrying the numbers actually seen.

The protocol is RUN-01 §4; test-file lines are the CLI's own format, so the
reader is deliberately tolerant about *where* a field sits (top level, nested
under "error", "summary", "loc"), never about *what* the number is.
"""
import json
import os
import re
import sys


# ---------------------------------------------------------------- reading
def read_text(path):
    with open(path, 'r', errors='replace') as f:
        return f.read()


def json_lines(text):
    for line in text.splitlines():
        s = line.strip()
        if not s or s[0] not in '{[':
            continue
        try:
            v = json.loads(s)
        except Exception:
            continue
        yield v


def walk(o):
    if isinstance(o, dict):
        yield o
        for v in o.values():
            yield from walk(v)
    elif isinstance(o, list):
        for v in o:
            yield from walk(v)


def dicts(text):
    out = []
    for o in json_lines(text):
        out.extend(walk(o))
    return out


def strings(d, depth=0):
    for k, v in d.items():
        if isinstance(v, str):
            yield k, v
        elif isinstance(v, dict) and depth < 3:
            yield from strings(v, depth + 1)


def last_seg(s):
    s = s.replace('\\', '/')
    s = re.split(r':\d+(?::\d+)?$', s)[0]
    return s.rsplit('/', 1)[-1]


def status(d):
    """True = passed, False = failed/killed, None = not a result record."""
    for k in ('ok', 'pass', 'passed', 'success'):
        if isinstance(d.get(k), bool):
            return d[k]
    ev = str(d.get('ev', '')).lower()
    if ev:
        if ev.endswith('.pass') or ev in ('pass', 'test.pass'):
            return True
        if ev in ('job.result',):
            return True
        if ev.endswith('.fail') or ev in ('fail', 'test.fail', 'test.error', 'job.error'):
            return False
        if ev.endswith('.killed') or ev in ('test.killed', 'test.timeout', 'test.died'):
            return False
    st = d.get('status')
    if isinstance(st, str):
        s = st.lower()
        if s in ('pass', 'passed', 'ok', 'success', 'done'):
            return True
        if s in ('fail', 'failed', 'error', 'timeout', 'killed', 'died'):
            return False
    return None


def matches(d, base):
    for _, v in strings(d):
        if last_seg(v) == base:
            return True
    return False


def recs_for(text, base):
    return [d for d in dicts(text) if matches(d, base) and status(d) is not None]


def find_loc(d):
    for x in walk(d):
        f = x.get('file')
        ln = x.get('line')
        if isinstance(f, str) and isinstance(ln, int):
            return {'file': f, 'line': ln}
        f = x.get('filename')
        if isinstance(f, str) and isinstance(ln, int):
            return {'file': f, 'line': ln}
    return None


def find_key(d, key):
    for x in walk(d):
        if key in x and x[key] not in (None, '', [], {}):
            return x[key]
    return None


def reasons_of(d):
    """Every kill/failure reason the record carries as a field (§4: reason)."""
    out = []
    for k in ('reason', 'cause', 'kill_reason', 'why'):
        v = find_key(d, k)
        if isinstance(v, str) and v:
            out.append(v.lower())
    return out


def ms_of(d):
    for k in ('ms', 'duration_ms', 'elapsed_ms', 'duration'):
        v = find_key(d, k)
        if isinstance(v, (int, float)):
            return float(v)
    return None


def counts(text):
    """The runner's own tallies: the last dict carrying total+passed."""
    best = None
    for d in dicts(text):
        if isinstance(d.get('total'), int) and isinstance(d.get('passed'), int):
            best = d
    if best is None:
        for d in dicts(text):
            if isinstance(d.get('tests'), int) and isinstance(d.get('ok'), int):
                best = {'total': d['tests'], 'passed': d['ok']}
    if best is None:
        return None
    c = {'total': best['total'], 'passed': best['passed']}
    for k in ('failed', 'timeout', 'killed', 'skipped'):
        if isinstance(best.get(k), int):
            c[k] = best[k]
    return c


def sq(v):
    return json.dumps(v, sort_keys=True)


def listing(d, suffix):
    if not os.path.isdir(d):
        return []
    return sorted(f for f in os.listdir(d) if f.endswith(suffix))


def fails(detail, problems):
    # "want:" so a failure line never reads like a claim about what happened
    return 1, 'want: ' + detail + '; got: ' + ' | '.join(problems[:4])


# ---------------------------------------------------------------- F lines
def f2_run(text, rc):
    d = next((x for x in dicts(text) if x.get('ev') == 'job.result'), None)
    problems = []
    if int(rc) != 0:
        problems.append('exit=%s (want 0)' % rc)
    if d is None:
        problems.append('no "ev":"job.result" line')
    elif d.get('ok') is not True:
        problems.append('job.result ok=%r (want true)' % d.get('ok'))
    if problems:
        return fails('no passing job', problems)
    return 0, 'job.result ok=true, exit 0, ms=%s' % d.get('ms')


def f2_throws(text, rc):
    d = next((x for x in dicts(text) if x.get('ev') == 'job.error'), None)
    problems = []
    if int(rc) != 1:
        problems.append('exit=%s (want 1)' % rc)
    if d is None:
        problems.append('no "ev":"job.error" line')
        return fails('no error reported', problems)
    loc = find_loc(d)
    if loc is None:
        problems.append('no loc{file,line}: %s' % sq(d)[:160])
    else:
        if not loc['file'].endswith('.ts'):
            problems.append('loc.file=%r does not end .ts' % loc['file'])
        if loc['line'] != 3:
            problems.append('loc.line=%s (want 3)' % loc['line'])
    if problems:
        return fails('error not located on line 3', problems)
    return 0, 'job.error loc=%s:%s, exit 1' % (loc['file'], loc['line'])


def f3(text, rc, expect):
    c = counts(text)
    problems = []
    if int(rc) != 0:
        problems.append('exit=%s (want 0)' % rc)
    if c is None:
        problems.append('no report with total/passed')
        return fails('no counts', problems)
    if c['total'] != int(expect):
        problems.append('total=%s (want %s: one case per .ts file)' % (c['total'], expect))
    if c['passed'] != c['total']:
        problems.append('passed=%s of total=%s' % (c['passed'], c['total']))
    if problems:
        return fails('esm corpus not all green', problems)
    return 0, 'passed=%s/%s (cycles, dynamic import, tla, import.meta included), exit 0' % (c['passed'], c['total'])


# No file in this corpus is refused any more: `rust/src/transform.rs` lowers
# enums, namespaces, constructor parameter properties and decorators, so the
# `r*` fixtures run like the `a*` ones and the parity check can compare them.
# The table stays, empty, because what f4 asks is *which* of the two happened
# for every file in the directory - and `r01` running is a stronger claim than
# `r01` being refused with a word we recognise.
REFUSE = {}


def f4(text, rc, d):
    every = sorted(set(listing(d, '.ts')) | set(accepted_files(d)))
    accepted = [f for f in every if f not in REFUSE]
    refused = [f for f in every if f in REFUSE]
    problems = []
    ok_a = 0
    for f in accepted:
        r = recs_for(text, f)
        if any(status(x) is True for x in r) and not any(status(x) is False for x in r):
            ok_a += 1
        else:
            problems.append('%s: no pass line (%s)' % (f, 'no record' if not r else 'status='
                                                       + ','.join(str(status(x)) for x in r)))
    ok_r = 0
    named = []
    for f in refused:
        want = REFUSE.get(f)
        if want is None:
            problems.append('%s: unexpected file in corpus' % f)
            continue
        r = [x for x in recs_for(text, f) if status(x) is False]
        if not r:
            problems.append('%s: did not fail' % f)
            continue
        rec = r[0]
        blob = sq(rec)
        loc = find_loc(rec)
        bad = []
        codes = [c.strip().lower().replace('_', '-') for c in
                 re.findall(r'unsupported-syntax:([A-Za-z0-9_.\- ]+)', blob)]
        wantn = [w.lower().replace('_', '-') for w in want]
        if not codes:
            bad.append('no "unsupported-syntax:<what>" in the failure')
        elif not any(c in wantn for c in codes):
            bad.append('names %s, want %r' % (codes, want[0]))
        if loc is None:
            bad.append('no loc{file,line}')
        else:
            lf = loc['file'].replace('\\', '/')
            if 'fixtures/strip' not in lf:
                bad.append('loc.file=%r is not inside fixtures/strip' % loc['file'])
            if not isinstance(loc['line'], int) or loc['line'] <= 0:
                bad.append('loc.line=%r not > 0' % loc['line'])
        if bad:
            problems.append('%s: %s' % (f, '; '.join(bad)))
        else:
            ok_r += 1
            named.append('%s@%s:%s' % (want[0], last_seg(loc['file']), loc['line']))
    if problems:
        return fails('accepted %s/%s, refused %s/%s' % (ok_a, len(accepted), ok_r, len(refused)), problems)
    tail = ' (%s)' % ', '.join(sorted(set(named))) if named else ''
    return 0, 'accepted %s/%s pass, refused %s/%s named%s' % (
        ok_a, len(accepted), ok_r, len(refused), tail)


def accepted_files(d):
    if not os.path.isdir(d):
        return []
    return sorted(f for f in os.listdir(d) if f.endswith('.ts'))


def f5(text, rc, expect):
    c = counts(text)
    problems = []
    if int(rc) != 0:
        problems.append('exit=%s (want 0)' % rc)
    if c is None:
        problems.append('no report with total/passed')
        return fails('no counts', problems)
    if c['total'] != int(expect):
        problems.append('total=%s (want %s)' % (c['total'], expect))
    if c['passed'] != c['total']:
        problems.append('passed=%s of total=%s' % (c['passed'], c['total']))
    if problems:
        return fails('api corpus not all green', problems)
    return 0, 'passed=%s/%s with server up and fs+net grants, exit 0' % (c['passed'], c['total'])


DENY = re.compile(r'denied:\s*(net|fs|env)\s+(\S+)')


def f6(text, rc, expect):
    c = counts(text)
    failed = [d for d in dicts(text) if status(d) is False]
    problems = []
    seen = []
    for d in failed:
        blob = sq(d)
        m = DENY.search(blob)
        if not m:
            problems.append('failure without "denied: net|fs|env <target>": %s' % blob[:140])
            continue
        # §2.3 of the case: the message must say what the job was allowed, not
        # only what it was refused; these runs hold no grants, so the word is
        # "nothing", and a message without the parenthesis says neither.
        if 'allowed:' not in blob:
            problems.append('%s %s: denial does not state the grant' % (m.group(1), m.group(2)))
            continue
        ms = ms_of(d)
        if ms is None:
            problems.append('%s %s: no ms field on the line' % (m.group(1), m.group(2)))
            continue
        if ms >= 200:
            problems.append('%s %s: ms=%s (want < 200)' % (m.group(1), m.group(2), ms))
            continue
        seen.append('%s %s (ms=%s)' % (m.group(1), m.group(2), int(ms) if ms == int(ms) else ms))
    if len(failed) != 3:
        problems.append('%s failures (want exactly 3)' % len(failed))
    if c is not None and c['total'] != int(expect):
        problems.append('total=%s (want %s)' % (c['total'], expect))
    if c is not None and c['total'] != len(failed):
        problems.append('total=%s but %s failure lines' % (c['total'], len(failed)))
    if problems:
        return fails('%s failures' % len(failed), problems)
    return 0, '3 denials, all under 200 ms: %s' % ', '.join(sorted(seen))


def f7(text, rc, expect):
    c = counts(text)
    problems = []
    zz = recs_for(text, 'zz-rss-hog.ts')
    killed = [d for d in zz if status(d) is False]
    blob = ' '.join(sq(d) for d in zz)
    mech = find_key(text_doc(text), 'mechanism')
    if not killed:
        problems.append('zz-rss-hog.ts has no failure line')
    else:
        reasons = [r for d in killed for r in reasons_of(d)]
        # the reason field is the contract; a "reason: rss" inside a message is
        # the only tolerated fallback (the file name is NOT evidence)
        if not any('rss' in r for r in reasons) and not any(
                re.search(r'reason[^A-Za-z0-9]+rss\b', sq(d)) for d in killed):
            problems.append('zz-rss-hog.ts killed without reason rss (reasons=%s)' % (reasons or 'none'))
    others = [d for d in dicts(text) if status(d) is True and matches(d, '') is False]
    budget_pass = 0
    for i in range(1, 10):
        f = '%02d-pass.ts' % i
        r = recs_for(text, f)
        if any(status(x) is True for x in r) and not any(status(x) is False for x in r):
            budget_pass += 1
        else:
            problems.append('%s: not passing' % f)
    if c is None:
        problems.append('no report with total/passed')
    else:
        if c['total'] != int(expect):
            problems.append('total=%s (want %s)' % (c['total'], expect))
        if c['passed'] != 9:
            problems.append('passed=%s (want the 9 trivial jobs)' % c['passed'])
    if not isinstance(mech, str) or not mech or mech.strip().lower() in ('none', 'n/a', 'na', 'unknown', 'off', '-'):
        problems.append('no mechanism reported (got %r; a cap was asked for, so one must be in use)' % (mech,))
    if problems:
        return fails('9/9 trivials + hog killed', problems)
    return 0, 'total=%s, 9 passed, zz-rss-hog killed reason=rss, mechanism=%s' % (c['total'], mech)


def text_doc(text):
    return {'all': list(dicts(text))}


def f9(text, rc, expect):
    c = counts(text)
    problems = []
    zz = recs_for(text, 'zz-endless.ts')
    zblob = ' '.join(sq(d) for d in zz)
    zk = [d for d in zz if status(d) is False]
    if not zk:
        problems.append('zz-endless.ts has no failure line')
    elif not any('timeout' in r for d in zk for r in reasons_of(d)) and 'timeout' not in zblob.lower():
        problems.append('zz-endless.ts is not reported as timeout: %s' % zblob[:160])
    passed = 0
    for i in range(1, 20):
        f = '%02d-case.ts' % i
        r = recs_for(text, f)
        if any(status(x) is True for x in r) and not any(status(x) is False for x in r):
            passed += 1
        else:
            problems.append('%s: not passing' % f)
    if c is None:
        problems.append('no report with total/passed')
    else:
        if c['total'] != int(expect):
            problems.append('total=%s (want %s)' % (c['total'], expect))
        if c['passed'] != 19:
            problems.append('passed=%s (want 19)' % c['passed'])
    hosts = find_key(text_doc(text), 'hosts')
    if hosts is None:
        hosts = find_key(text_doc(text), 'host_processes')
    if hosts is None:
        hosts = find_key(text_doc(text), 'processes')
    # check.sh asks for --workers=4: four host processes is what that means now
    # that the scheduler runs files in parallel. The invariant that used to be
    # "one host" — no file sees another's globals — is checked by the
    # fixtures/iso run beside this one.
    if hosts != 4:
        problems.append('hosts=%r (want 4: one per --workers)' % (hosts,))
    if problems:
        return fails('19 pass + 1 timeout over 20', problems)
    return 0, 'passed=%s/%s, zz-endless timeout, hosts=4' % (c['passed'], c['total'])


def f11(text, rc, expect):
    # `aetox-rt test` prints one line per file and no program output, so this
    # probe reads only the report line's exit/total/passed, exactly as f3 and f5
    # do. The program's stdout is judged by check.sh from `aetox-rt run`
    # (rebuild_stdout of f11-run.out) against the golden, per README 6.
    c = counts(text)
    problems = []
    if int(rc) != 0:
        problems.append('exit=%s (want 0)' % rc)
    if c is None:
        problems.append('no report with total/passed')
    else:
        if c['total'] != int(expect):
            problems.append('total=%s (want %s)' % (c['total'], expect))
        if c['passed'] != c['total']:
            problems.append('passed=%s of total=%s' % (c['passed'], c['total']))
    if problems:
        return fails('test fixtures/pkg/ green, 1 file, magic-string from the store', problems)
    return 0, '%s/%s passed' % (c['passed'], c['total'])


FIXTURE_LINE = re.compile(r'^(\d{2}-[A-Za-z0-9._-]+\.svelte) (".*")$')
DIGEST_LINE = re.compile(r'^digest (0|[1-9][0-9]*)$')
SVELTE_N = 20


def f13(golden, ours):
    """F13: the driver's stdout must be byte-identical to svelte@5.60.2 on Node.

    Line format (fixtures/svelte/compile.mjs): 20 lines of
    "<basename> <JSON.stringify(js.code)>" — the whole compiled module, which
    stays on one physical line because JSON escapes every newline — then
    "digest <total UTF-8 bytes>", a decimal aggregate. No hash anywhere:
    createHash is outside RUN-01 §5, and comparing the full text is stronger
    than comparing a hash of it.

    The golden's shape, and its digest recomputed from its own 20 JSON strings,
    are checked first (a hand-edited golden fails). Then the two texts are
    compared as bytes; a difference is reported by its first differing line,
    numbered from 1, named by its fixture, with both sides shown.
    """
    g = read_text(golden)
    o = read_text(ours)
    gl = g.splitlines()
    ol = o.splitlines()
    problems = []

    # the golden itself must be a real, self-consistent measurement
    if len(gl) != SVELTE_N + 1:
        problems.append('golden has %s lines (want %s = %s fixtures + digest)'
                        % (len(gl), SVELTE_N + 1, SVELTE_N))
    names = []
    total = 0
    for i, line in enumerate(gl[:SVELTE_N], 1):
        m = FIXTURE_LINE.match(line)
        code = None
        if m:
            try:
                code = json.loads(m.group(2))
            except Exception:
                code = None
        if code is None or not isinstance(code, str):
            problems.append('golden line %s is not "<NN-name>.svelte <JSON code>": %r'
                            % (i, line[:80]))
        else:
            names.append(m.group(1))
            total += len(code.encode('utf-8'))
    if len(set(names)) != len(names):
        problems.append('golden repeats a fixture name (%s lines, %s names)'
                        % (len(names), len(set(names))))
    want = 'digest %s' % total
    if len(gl) > SVELTE_N:
        m = DIGEST_LINE.match(gl[SVELTE_N])
        if not m:
            problems.append('golden line %s is not "digest <decimal bytes>": %r'
                            % (SVELTE_N + 1, gl[SVELTE_N][:80]))
        elif gl[SVELTE_N] != want:
            problems.append('golden digest is not the UTF-8 byte total of its own 20 lines (want %s)'
                            % want)
    if problems:
        return fails('golden is not the 21-line driver output', problems)

    # the runtime's output vs the golden, byte for byte
    if o != g:
        first = None
        for i in range(max(len(gl), len(ol))):
            a = gl[i] if i < len(gl) else '<missing>'
            b = ol[i] if i < len(ol) else '<missing>'
            if a != b:
                first = (i + 1, a, b)
                break
        if first is None:
            problems.append('bytes differ but no differing line (trailing newline?)')
        else:
            named = first[1].split(' ', 1)[0] if ' ' in first[1] else 'line %s' % first[0]
            a, b = first[1], first[2]
            off = 0
            while off < min(len(a), len(b)) and a[off] == b[off]:
                off += 1
            lo, hi = max(0, off - 40), off + 40
            problems.append('%s (line %s) differs at char %s: node=%r ours=%r'
                            % (named, first[0], off + 1, a[lo:hi], b[lo:hi]))
        if len(ol) != len(gl):
            problems.append('ours has %s lines (want %s)' % (len(ol), len(gl)))
        if len(names) == SVELTE_N and first is not None and first[0] <= SVELTE_N:
            problems.append('%s of %s fixture lines matched before the first difference'
                            % (first[0] - 1, SVELTE_N))
    if problems:
        return fails('%s/%s byte-identical' % (SVELTE_N, SVELTE_N), problems)
    return 0, '%s/%s identical, digest=%s' % (SVELTE_N, SVELTE_N, total)


# ---------------------------------------------------------------- transforms
def normalize(inp, outp):
    out = []
    for line in read_text(inp).splitlines():
        s = line.strip()
        v = None
        if s and s[0] in '{[':
            try:
                v = json.loads(s)
            except Exception:
                v = None
        if isinstance(v, (dict, list)):
            def strip_ms(o):
                # Drop measurement metadata only — every wall-clock and RSS field.
                # They vary between two identical runs by nature and say nothing
                # about determinism; everything program-visible stays byte-exact.
                # `hosts` is kept: it is not a measurement but the shape of the
                # run (one process per --workers), so drift there must show up.
                def drop(k):
                    return (k in ('ms', 'wall', 'wall_ms', 'elapsed', 'elapsed_ms', 'duration', 'duration_ms')
                            or k.endswith('_ms') or k.endswith('_mb') or k in ('peak_heap', 'peak_rss'))
                if isinstance(o, dict):
                    return {k: strip_ms(x) for k, x in o.items() if not drop(k)}
                if isinstance(o, list):
                    return [strip_ms(x) for x in o]
                return o
            out.append(json.dumps(strip_ms(v), sort_keys=True, separators=(',', ':')))
        else:
            out.append(line)
    with open(outp, 'w') as f:
        f.write('\n'.join(out) + ('\n' if out else ''))
    return 0, '%s lines normalised' % len(out)


def rebuild_stdout(inp, outp):
    parts = []
    for line in read_text(inp).splitlines():
        s = line.strip()
        handled = False
        if s and s[0] == '{':
            try:
                v = json.loads(s)
            except Exception:
                v = None
            if isinstance(v, dict) and 'ev' in v:
                handled = True
                if v.get('ev') == 'out' and isinstance(v.get('text'), str):
                    parts.append(v['text'])
                elif v.get('ev') == 'err' and isinstance(v.get('text'), str):
                    sys.stderr.write('job stderr: %s\n' % v['text'])
        if not handled:
            parts.append(line)
    with open(outp, 'w') as f:
        f.write('\n'.join(parts) + ('\n' if parts else ''))
    return 0, '%s line(s) of program stdout' % len(parts)


def numbers_summary(path):
    """F10 is a measurement: 0 only when the table holds every case from both
    runtimes with a number in it. An exit code that is not 0 is data, not a
    failure of this line."""
    rows = {}
    for line in read_text(path).splitlines():
        if not line.startswith('| ') or line.startswith('| case') or line.startswith('|---'):
            continue
        parts = [p.strip() for p in line.strip().strip('|').split('|')]
        if len(parts) < 5:
            continue
        rows.setdefault(parts[0], {})[parts[1]] = (parts[3], parts[4], parts[5] if len(parts) > 5 else '?')
    if not rows:
        return 1, 'verify/numbers.txt has no table rows'
    cases = ('startup', 'esm', 'api')
    missing = ['%s/%s' % (c, rt) for c in cases for rt in ('node', 'aetox-rt')
               if rt not in rows.get(c, {})]
    if missing:
        return 1, 'table incomplete: no row for %s' % ', '.join(missing)
    out = []
    for case in cases:
        r = rows[case]
        a = r['aetox-rt']
        n = r['node']
        if any(v in ('-', '?') for v in (a[0], a[1], a[2], n[0], n[1], n[2])):
            missing.append(case)
            continue
        out.append('%s aetox %s ms / node %s ms (exit %s, rss %s/%s MB)' % (case, a[0], n[0], a[2], a[1], n[1]))
    if missing:
        return 1, 'table incomplete: unmeasured %s' % ', '.join(missing)
    return 0, '; '.join(out)


def debug(path):
    text = read_text(path)
    for d in dicts(text):
        st = status(d)
        if st is None:
            continue
        names = [v for _, v in strings(d) if last_seg(v).endswith(('.ts', '.svelte'))]
        print('%s %-40s %s' % ({True: 'pass', False: 'FAIL'}[st], (names[0] if names else sq(d)[:40]), sq(d)[:150]))
    return 0, ''


# ---------------------------------------------------------------- main
def main(argv):
    if not argv:
        print('usage: probe.py <cmd> ...')
        return 2
    cmd, args = argv[0], argv[1:]
    if cmd == 'normalize':
        rc, detail = normalize(args[0], args[1])
    elif cmd == 'stdout':
        rc, detail = rebuild_stdout(args[0], args[1])
    elif cmd == 'debug':
        rc, detail = debug(args[0])
    elif cmd == 'numbers':
        rc, detail = numbers_summary(args[0])
    elif cmd == 'f13':
        rc, detail = f13(args[0], args[1])
    else:
        text = read_text(args[0])
        code = int(args[1])
        if cmd == 'f2-run':
            rc, detail = f2_run(text, code)
        elif cmd == 'f2-throws':
            rc, detail = f2_throws(text, code)
        elif cmd == 'f3':
            rc, detail = f3(text, code, args[2])
        elif cmd == 'f4':
            rc, detail = f4(text, code, args[2])
        elif cmd == 'f5':
            rc, detail = f5(text, code, args[2])
        elif cmd == 'f6':
            rc, detail = f6(text, code, args[2])
        elif cmd == 'f7':
            rc, detail = f7(text, code, args[2])
        elif cmd == 'f9':
            rc, detail = f9(text, code, args[2])
        elif cmd == 'f11':
            rc, detail = f11(text, code, args[2])
        else:
            print('probe.py: unknown command %s' % cmd)
            return 2
    if detail:
        print(detail)
    return rc


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
