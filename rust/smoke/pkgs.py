import json, os, sys

root = sys.argv[1]
for name in sorted(os.listdir(root)):
    if name.startswith("."):
        continue
    base = os.path.join(root, name)
    entries = []
    if name.startswith("@"):
        entries = [name + "/" + s for s in sorted(os.listdir(base))]
    else:
        entries = [name]
    for p in entries:
        f = os.path.join(root, p, "package.json")
        if not os.path.exists(f):
            print("%-34s MISSING" % p)
            continue
        d = json.load(open(f))
        e = d.get("exports")
        kind = "exports" if e else ("main " + str(d.get("main")))
        print("%-34s v%-10s type=%-10s %s" % (p, d.get("version", "?"), str(d.get("type", "-")), kind))
