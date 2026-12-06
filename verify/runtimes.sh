#!/usr/bin/env bash
# The job families beside more than one runtime: aetox-rt, node, bun and deno,
# on the same files, the same machine and the same measure (wall + whole-tree
# RSS, verify/measure.py).
#
#   bash verify/runtimes.sh            all four runtimes, the families below
#   BUN=… DENO=… bash verify/runtimes.sh   point at other builds
#
# A runtime that is not on PATH (bun and deno are not, on this machine) is
# skipped with its name in the table, never guessed at.
#
# The convention for a corpus row is the one verify/numbers.txt has used since
# the first table: aetox-rt runs a directory in ONE process (a fresh isolate per
# file), node/bun/deno have no directory mode here, so their row is N processes,
# one file each. The note column says so on every row, and a corpus that failed
# is reported as FAILED — a cost from files that did not run is not a number.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
NODE=$ROOT/.tools/node/bin/node
AETOX=$ROOT/bin/aetox-rt
BUN=${BUN:-/tmp/tools/bun-linux-x64/bun}
DENO=${DENO:-/tmp/tools/deno/deno}
OUT=$ROOT/.aetox-rt/tmp/runtimes
BENCH=${HOME:-/root}/aetox-bench
FLOOR=$BENCH/node_modules/aria-query
mkdir -p "$OUT"
: >"$OUT/rows.txt"

say() { printf '%s\n' "$*" >>"$OUT/rows.txt"; }

# one measured run: family, runtime, note, command...
run() {
  local fam=$1 rt=$2 note=$3
  shift 3
  python3 verify/measure.py --out "$OUT/$fam-$rt.json" -- "$@" >>"$OUT/$fam-$rt.log" 2>&1
  local wall rss rc
  wall=$(grep -o '"wall_ms": [0-9.]*' "$OUT/$fam-$rt.json" 2>/dev/null | cut -d' ' -f2)
  rss=$(grep -o '"peak_rss_mb": [0-9.]*' "$OUT/$fam-$rt.json" 2>/dev/null | cut -d' ' -f2)
  rc=$(grep -o '"exit": -\?[0-9]*' "$OUT/$fam-$rt.json" 2>/dev/null | cut -d' ' -f2)
  say "$fam	$rt	${wall:-?}	${rss:-?}	${rc:-?}	$note"
}

[ -x "$AETOX" ] || { echo "runtimes: bin/aetox-rt is not built"; exit 2; }
[ -x "$NODE" ] || { echo "runtimes: $NODE is not executable"; exit 2; }

# ---- family 1: one-shot startup, one file, the shape a person types ---------
F1=$ROOT/fixtures/ts/empty.ts
run startup aetox "run empty.ts" "$AETOX" run "$F1"
run startup node "node --experimental-strip-types" "$NODE" --experimental-strip-types "$F1"
[ -x "$BUN" ] && run startup bun "bun empty.ts" "$BUN" "$F1"
[ -x "$DENO" ] && run startup deno "deno run -A" "$DENO" run -A "$F1"

# ---- family 2: the floor corpus — 154 files that import nothing --------------
if [ -d "$FLOOR" ]; then
  find "$FLOOR" -name '*.js' -type f | sort >"$OUT/floor.list"
  N=$(wc -l <"$OUT/floor.list")
  run floor aetox "$N files, one process" "$AETOX" test --allow-fs="$BENCH" "$FLOOR"
  run floor node "$N files, one process each" bash "$ROOT/verify/runtimes-loop.sh" "$NODE" "$OUT/floor.list"
  [ -x "$BUN" ] && run floor bun "$N files, one process each" bash "$ROOT/verify/runtimes-loop.sh" "$BUN" "$OUT/floor.list"
  [ -x "$DENO" ] && run floor deno "$N files, one process each" bash "$ROOT/verify/runtimes-loop.sh" "$DENO" "$OUT/floor.list" run -A
else
  say "floor	—	skip	skip	skip	no corpus at $FLOOR (run verify/matrix.sh once to copy it)"
fi

# ---- family 3: one body-heavy job — 20 components, 258 modules --------------
C=$ROOT/fixtures/svelte/compile.mjs
run svelte aetox "compile 20 components" "$AETOX" run --allow-fs="$ROOT" --timeout=120s "$C"
run svelte node "compile 20 components" "$NODE" "$C"
[ -x "$BUN" ] && run svelte bun "compile 20 components" "$BUN" "$C"
[ -x "$DENO" ] && run svelte deno "compile 20 components, --node-modules-dir=manual" "$DENO" run -A --node-modules-dir=manual "$C"

# ---- family 4: eight jobs at once, whole-tree peak RSS ----------------------
if [ -d "$FLOOR" ]; then
  run eight aetox "8 hosts, fresh isolate per file" "$AETOX" test --workers=8 --allow-fs="$BENCH" "$FLOOR"
  run eight node "8 processes, one eighth each" bash "$ROOT/verify/runtimes-eight.sh" "$NODE" "$OUT/floor.list"
  [ -x "$BUN" ] && run eight bun "8 processes, one eighth each" bash "$ROOT/verify/runtimes-eight.sh" "$BUN" "$OUT/floor.list"
  [ -x "$DENO" ] && run eight deno "8 processes, one eighth each" bash "$ROOT/verify/runtimes-eight.sh" "$DENO" "$OUT/floor.list" run -A
fi

printf 'family\truntime\twall_ms\tpeak_rss_mb\texit\tnote\n'
awk -F'\t' '{ printf "%s\t%s\t%s\t%s\t%s\t%s\n", $1, $2, $3, $4, $5, $6 }' "$OUT/rows.txt" | column -t -s$'\t'
