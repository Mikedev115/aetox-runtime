"""Asks the person's own Python, outside any container, and only reads.

  probe.py index             which packages there are, what each is imported as and needs
  probe.py files NAME...     the files of these packages: [path, path below site-packages]
  probe.py compile DIR NAME...   bytecode of these packages, by either name, and of all they need, for a
                             pycache_prefix DIR; without a name that of the standard library"""
import importlib.metadata as md, json, os, re, sys, sysconfig

flat = lambda n: re.sub(r'[-_.]+', '-', n).lower()
roots = list(dict.fromkeys(os.path.normpath(sysconfig.get_path(k)) for k in ('purelib', 'platlib')))
if os.name == 'posix':                                  # a system's own packages lie in a folder of their own
    import site
    roots = [r for r in dict.fromkeys(map(os.path.realpath, roots + site.getsitepackages())) if os.path.isdir(r)]


def ours():
    """name -> distribution, the first one found, as an import would"""
    out = {}
    for d in md.distributions(path=roots):
        if d.metadata and d.metadata['Name']:
            out.setdefault(flat(d.metadata['Name']), d)
    return out


def loose():
    """import names in the folders themselves: a system's packages come without a list of their files"""
    for r in roots:
        for e in os.scandir(r):
            t = e.name.split('.')[0]
            if t.isidentifier() and t != '__pycache__' and (e.is_dir() or re.search(r'\.(py|so)$', e.name)):
                yield t, e.path


def interpreter():
    """the program itself, not the link in an environment, and what it reads outside /usr"""
    exe, base = os.path.realpath(getattr(sys, '_base_executable', None) or sys.executable), os.path.realpath(sys.base_prefix)
    see = [exe, *(os.path.join(base, d) for d in ('lib', 'lib64')), *(os.path.realpath(sysconfig.get_path(k)) for k in ('stdlib', 'platstdlib')), *roots]
    return dict(exe=exe, see=[p for p in dict.fromkeys(see) if os.path.exists(p) and not p.startswith('/usr/')])


# Extras that are for the people who work on a package, not for those who use it.
WORK = re.compile(r'(.*[-_])?(dev(elop(ment)?)?|tests?|testing|docs?|doc|lint|linting|typing|types|mypy|build|release|style|quality|cov|coverage|bench(mark)?s?|ci)([-_].*)?', re.I)


def index():
    dists, imports, all_ = {}, {}, ours()
    for n, d in all_.items():
        needs, extras, work, every = set(), set(), set(), set()
        for r in d.requires or []:
            name, extra = flat(re.match(r'[A-Za-z0-9._-]+', r)[0]), re.search(r'''extra == ['"]([^'"]+)''', r)
            if not extra:
                needs.add(name)
            elif name in all_ and name != n:                # an extra "all" may hold those for the work too
                (work if WORK.fullmatch(extra[1]) else every if re.fullmatch('all|full|complete', extra[1], re.I) else extras).add(name)
        dists[n] = dict(version=d.version, needs=sorted(needs), extras=sorted((extras | every - work) - needs), size=sum(f.size or 0 for f in d.files or []), listed=d.files is not None)
        tops = set((d.read_text('top_level.txt') or '').split()) or {re.split(r'[./]', str(f).replace('\\', '/'))[0] for f in d.files or [] if re.search(r'\.(py|pyd)$', str(f)) and not str(f).startswith('..')}
        for t in tops:
            if t.isidentifier():
                imports.setdefault(t, []).append(n)
    more = {}
    if os.name == 'posix':
        for t, _ in loose():
            imports.setdefault(t, [])
        more = interpreter()
    return dict(more, version='.'.join(map(str, sys.version_info[:3])), implementation=sys.implementation.name, bits=64 if sys.maxsize > 2**32 else 32, base=os.path.realpath(sys.base_prefix),
                sites=[[r, os.stat(r).st_mtime_ns] for r in roots if os.path.isdir(r)], stdlib=sorted(sys.stdlib_module_names), dists=dists, imports=imports)


def files(names):
    out, all_ = {}, ours()
    for n in names:
        out[n] = []
        for f in all_[n].files or []:
            p = os.path.normpath(all_[n].locate_file(f))    # one that lies elsewhere, like a script, is left out
            for r in roots:
                if p.startswith(r + os.sep):
                    out[n].append([p, os.path.relpath(p, r)]); break
    return out


def closure(names):
    """the names these are imported by, and all that their packages need"""
    i, todo, seen = index(), list(names), set()
    while todo:
        n = todo.pop()
        if n not in seen:
            seen.add(n)
            todo += i['imports'].get(n, [])
            if flat(n) in i['dists']:
                todo += i['dists'][flat(n)]['needs'] + [t for t, d in i['imports'].items() if flat(n) in d or flat(t) == flat(n)]
    return seen


def compile_(into, names):
    """Compiling runs nothing of the package. A file that does not compile is left out, an import says why."""
    import compileall
    skip = {'__pycache__', 'site-packages', 'dist-packages', 'test', 'idlelib', 'tkinter', 'turtledemo', 'ensurepip'} if not names else {'__pycache__'}
    tops = closure(names) if names else ()
    todo = []
    for p in [p for t, p in loose() if t in tops] if names else [sysconfig.get_path('stdlib')]:
        if p.endswith('.py'):
            todo.append(p)
        for d, dirs, fs in os.walk(p):
            dirs[:] = [x for x in dirs if x not in skip]
            todo += [os.path.join(d, x) for x in fs if x.endswith('.py')]
    # Forked here and not by compileall: its workers may start anew, without the
    # prefix, and would then write beside the person's own sources.
    sys.pycache_prefix = into
    half, workers = max(1, (os.cpu_count() or 2) // 2), []
    for k in range(half):
        pid = os.fork()
        if not pid:
            try:
                for f in todo[k::half]:
                    compileall.compile_file(f, quiet=2)
                os._exit(0)
            finally:
                os._exit(1)
        workers.append(pid)
    if any([os.waitpid(p, 0)[1] for p in workers]):
        sys.exit('the bytecode could not be written')
    return len(todo)


if __name__ == '__main__':
    verb, *rest = sys.argv[1:]
    print(json.dumps(index() if verb == 'index' else files(rest) if verb == 'files' else compile_(rest[0], rest[1:])))
