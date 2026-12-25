"""Asks the person's own Python, outside any container, and only reads.

  probe.py index             which packages there are, what each is imported as and needs
  probe.py files NAME...     the files of these packages: [path, path below site-packages]"""
import importlib.metadata as md, json, os, re, sys, sysconfig

flat = lambda n: re.sub(r'[-_.]+', '-', n).lower()
roots = list(dict.fromkeys(os.path.normpath(sysconfig.get_path(k)) for k in ('purelib', 'platlib')))


def ours():
    """name -> distribution, the first one found, as an import would"""
    out = {}
    for d in md.distributions(path=roots):
        if d.metadata and d.metadata['Name']:
            out.setdefault(flat(d.metadata['Name']), d)
    return out


def index():
    dists, imports = {}, {}
    for n, d in ours().items():
        needs = sorted({flat(re.match(r'[A-Za-z0-9._-]+', r)[0]) for r in d.requires or [] if 'extra ==' not in r})
        dists[n] = dict(version=d.version, needs=needs, listed=d.files is not None)
        tops = set((d.read_text('top_level.txt') or '').split()) or {re.split(r'[./]', str(f).replace('\\', '/'))[0] for f in d.files or [] if re.search(r'\.(py|pyd)$', str(f)) and not str(f).startswith('..')}
        for t in tops:
            if t.isidentifier():
                imports.setdefault(t, []).append(n)
    return dict(version='.'.join(map(str, sys.version_info[:3])), implementation=sys.implementation.name, bits=64 if sys.maxsize > 2**32 else 32, base=os.path.realpath(sys.base_prefix),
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


print(json.dumps(index() if sys.argv[1] == 'index' else files(sys.argv[2:])))
