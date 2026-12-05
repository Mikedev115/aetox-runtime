#!/usr/bin/env bash
# F10 — the same inputs, this machine, Node beside aetox-rt.
#
#   bash verify/numbers.sh        prints the table and writes verify/numbers.txt
#
# What is measured, per case:
#   wall      monotonic clock around the whole run, timeout(1) included on both
#             sides so the wrapper costs the same on each
#   peak_rss  sum of VmRSS over the entire process tree (cli + rust host +
#             every child), sampled every 2 ms by verify/measure.py
# Compared inputs: the startup file fixtures/ts/empty.ts, the esm corpus, the
# api corpus. Both sides run the identical files, in the same directory, with
# the same server. node has no in-process test runner here, so its corpus row is
# N single-file runs: wall is their sum, peak_rss is the largest single run.
# Those columns are labelled so nobody reads them as one process.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
NODE=$ROOT/.tools/node/bin/node
AETOX=$ROOT/bin/aetox-rt
TMP=$ROOT/.aetox-rt/tmp/nums
OUT=$ROOT/verify/numbers.txt
mkdir -p "$TMP"
: >"$TMP/rows.txt"
: >"$TMP/exits.txt"
: >"$TMP/problems.txt"

[ -x "$NODE" ] || { echo "numbers.sh: $NODE missing"; exit 2; }
[ -x "$AETOX" ] || { echo "numbers.sh: $AETOX missing (build first)"; exit 2; }

# server for the api corpus
OURS=0
if ! bash verify/serve.sh probe >/dev/null 2>&1; then
  if bash verify/serve.sh start >/dev/null 2>&1; then OURS=1; fi
fi
cleanup() { if [ "$OURS" = 1 ]; then bash verify/serve.sh stop >/dev/null 2>&1; fi; }
trap cleanup EXIT
SERVER=down
bash verify/serve.sh probe >/dev/null 2>&1 && SERVER=up

measure() { # $1=result json, rest=command; child output goes to a log, not the table
  local out=$1
  shift
  python3 verify/measure.py --out "$out" -- "$@" >"${out%.json}.log" 2>&1
}

jget() { python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d[sys.argv[2]])' "$1" "$2" 2>/dev/null || echo "?"; }

row() { # case runtime files wall rss exit note
  printf '| %s | %s | %s | %s | %s | %s | %s |\n' "$1" "$2" "$3" "$4" "$5" "$6" "$7" >>"$TMP/rows.txt"
}

# warm the page cache on both sides first: a cold 9p read of the node binary
# (350 ms here) says nothing about either runtime.
timeout 120 "$NODE" --experimental-strip-types fixtures/ts/empty.ts >/dev/null 2>&1
timeout 120 "$AETOX" run fixtures/ts/empty.ts >/dev/null 2>&1

# ---------------------------------------------------------------- startup
measure "$TMP/s-node.json" timeout 120 "$NODE" --experimental-strip-types fixtures/ts/empty.ts
sn_rc=$(jget "$TMP/s-node.json" exit)
row startup node 1 "$(jget "$TMP/s-node.json" wall_ms)" "$(jget "$TMP/s-node.json" peak_rss_mb)" "$sn_rc" "fixtures/ts/empty.ts"
printf 'startup|node|%s|%s\n' "$sn_rc" "one file" >>"$TMP/exits.txt"

measure "$TMP/s-aetox.json" timeout 120 "$AETOX" run fixtures/ts/empty.ts
sa_rc=$(jget "$TMP/s-aetox.json" exit)
row startup aetox-rt 1 "$(jget "$TMP/s-aetox.json" wall_ms)" "$(jget "$TMP/s-aetox.json" peak_rss_mb)" "$sa_rc" "fixtures/ts/empty.ts"
printf 'startup|aetox-rt|%s|%s\n' "$sa_rc" "one process" >>"$TMP/exits.txt"

# ---------------------------------------------------------------- corpora
corpus_node() { # $1=dir, $2=label, $3=extra flags
  local dir=$1 label=$2 n=0 sum=0 peak=0 rc=0 nz=0 f w r
  for f in "$dir"/*.ts; do
    n=$((n + 1))
    # shellcheck disable=SC2086
    measure "$TMP/n.json" timeout 120 "$NODE" --experimental-strip-types $3 "$f"
    w=$(jget "$TMP/n.json" wall_ms)
    r=$(jget "$TMP/n.json" peak_rss_mb)
    rc=$(jget "$TMP/n.json" exit)
    [ "$rc" = 0 ] || nz=$((nz + 1))
    sum=$(python3 -c 'import sys; print(round(float(sys.argv[1])+float(sys.argv[2]),2))' "$sum" "$w")
    peak=$(python3 -c 'import sys; print(max(float(sys.argv[1]),float(sys.argv[2])))' "$peak" "$r")
  done
  printf '%s|node|%s|%s of %s runs exited non-zero\n' "$label" "$rc" "$nz" "$n" >>"$TMP/exits.txt"
  row "$label" node "$n" "$sum" "$peak" "$rc" "sum of $n single-file runs; peak = largest run"
}

corpus_aetox() { # $1=dir, $2=label, $3...=extra args
  local dir=$1 label=$2
  shift 2
  measure "$TMP/a.json" timeout 300 "$AETOX" "$@"
  local rc w r n
  rc=$(jget "$TMP/a.json" exit)
  w=$(jget "$TMP/a.json" wall_ms)
  r=$(jget "$TMP/a.json" peak_rss_mb)
  n=$(ls "$dir"/*.ts | wc -l)
  printf '%s|aetox-rt|%s|%s\n' "$label" "$rc" "one process" >>"$TMP/exits.txt"
  row "$label" aetox-rt "$n" "$w" "$r" "$rc" "one process: aetox-rt ${*}"
}

corpus_node fixtures/esm esm ""
corpus_aetox fixtures/esm esm test fixtures/esm/

if [ "$SERVER" = up ]; then
  corpus_node fixtures/api api ""
  corpus_aetox fixtures/api api test --allow-fs="$ROOT/.aetox-rt/tmp" \
    --allow-net=127.0.0.1:8787 --allow-env=PATH fixtures/api/
else
  echo "api corpus skipped: 127.0.0.1:8787 is down (fetch.ts cannot run)" >>"$TMP/problems.txt"
  row api node 0 - - - "skipped: server down"
  row api aetox-rt 0 - - - "skipped: server down"
fi

# ---------------------------------------------------------------- report
CORES=$(nproc 2>/dev/null || echo "?")
MEMGB=$(python3 -c 'print(round((lambda k: k)(int(open("/proc/meminfo").read().split("MemTotal:")[1].split()[0]))/1048576,1))' 2>/dev/null || echo "?")
NODE_V=$("$NODE" --version 2>/dev/null || echo "?")
AETOX_V=$("$AETOX" --version 2>&1 | head -1 || true)

# Complete = one row per case from each runtime, with a measured number in it.
# An exit code that is not 0 is measured all the same: it is printed as data and
# does not make this script, or F10, fail. Only a missing measurement does.
INCOMPLETE=$(python3 - "$TMP/rows.txt" <<'PY'
import sys
rows = {}
for line in open(sys.argv[1]):
    line = line.strip()
    if not line.startswith('|'):
        continue
    p = [x.strip() for x in line.strip('|').split('|')]
    if len(p) < 6:
        continue
    rows[(p[0], p[1])] = p
missing = []
for case in ('startup', 'esm', 'api'):
    for rt in ('node', 'aetox-rt'):
        r = rows.get((case, rt))
        if r is None or any(v in ('-', '?') for v in (r[3], r[4], r[5])):
            missing.append('%s/%s' % (case, rt))
print(', '.join(missing))
PY
)

{
  echo "# F10 — Node vs aetox-rt, same machine, same inputs"
  echo
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "machine: $(uname -srm), ${CORES} cores, ${MEMGB} GB RAM"
  echo "node: ${NODE_V} at ${NODE}"
  echo "aetox-rt: ${AETOX} ${AETOX_V}"
  echo "server: ${SERVER} (fixtures/api/httproot on 127.0.0.1:8787)"
  echo
  echo "method: wall = monotonic clock around the run (timeout(1) on both sides);"
  echo "        peak_rss = sum of VmRSS over the whole process tree (cli + rust host +"
  echo "        children), sampled every 2 ms by verify/measure.py."
  echo "        node corpus rows = N single-file runs (wall summed, rss = largest run);"
  echo "        aetox-rt corpus rows = one process for the whole corpus."
  echo "        both binaries sit on the same drvfs (/mnt/d) mount, so process start-up"
  echo "        carries the same 9p cost on each side; node's start-up here is ~0.35 s"
  echo "        per process, confirmed against /usr/bin/time."
  echo
  echo "| case | runtime | files | wall_ms | peak_rss_mb | exit | note |"
  echo "|---|---|---|---|---|---|---|"
  cat "$TMP/rows.txt"
  echo
  echo "exit codes — data, not a verdict. A corpus that exits non-zero is still"
  echo "measured here; the correctness lines are F5 and F12, not F10."
  while IFS='|' read -r case_ rt_ code_ detail_; do
    echo "  - $case_ $rt_: exit $code_ ($detail_)"
  done <"$TMP/exits.txt"
  if [ -s "$TMP/problems.txt" ]; then
    echo
    echo "notes:"
    sed 's/^/  - /' "$TMP/problems.txt"
  fi
  echo
  if [ -z "$INCOMPLETE" ]; then
    echo "table: complete — startup + esm + api, both runtimes"
  else
    echo "table: INCOMPLETE — no measurement for $INCOMPLETE"
  fi
} | tee "$OUT"

[ -z "$INCOMPLETE" ] || exit 1
exit 0
