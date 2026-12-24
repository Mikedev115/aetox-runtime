"""Says where this interpreter lives and which files the named packages need. Runs with the person's own Python, outside any container; it only reads."""
import importlib.metadata as md, json, os, re, sys, sysconfig


def closure(names):
    seen, todo = {}, list(names)
    while todo:
        want = todo.pop(); key = re.sub(r'[-_.]+', '-', want).lower()
        if key in seen:
            continue
        try:
            d = md.distribution(want)
        except md.PackageNotFoundError:
            if want in names:
                sys.exit(f'package {want!r} is not installed in {sys.executable}')
            continue                                    # a requirement for another platform
        seen[key] = d
        for r in d.requires or []:
            if 'extra ==' not in r:
                todo.append(re.match(r'[A-Za-z0-9._-]+', r)[0])
    return seen


got = closure(sys.argv[1:]); files = []; roots = {os.path.normpath(sysconfig.get_path(k)) for k in ('purelib', 'platlib')}
for d in got.values():
    if d.files is None:
        sys.exit(f"package {d.metadata['Name']!r} has no list of its files")
    for f in d.files:
        p = os.path.normpath(d.locate_file(f))          # one that lies elsewhere, like a script, is left out
        for r in roots:
            if p.startswith(r + os.sep):
                files.append([p, os.path.relpath(p, r)]); break
print(json.dumps(dict(version='.'.join(map(str, sys.version_info[:3])), implementation=sys.implementation.name, bits=64 if sys.maxsize > 2**32 else 32, base=os.path.realpath(sys.base_prefix),
                      packages=sorted(f'{k}=={d.version}' for k, d in got.items()), files=files)))
