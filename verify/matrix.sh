#!/usr/bin/env bash
# The job families aetox-rt is judged on, each measured against node on the
# same machine and the same files. One row per family whose node counterpart
# exists; a family with none is named in docs/reports/, never invented here.
#
#   bash verify/matrix.sh            # writes .aetox-rt/tmp/matrix/*.txt, prints the table
#
# Corpora are copied to $HOME first: on /mnt/d every resolve pays the 9p toll,
# and a per-file number from drvfs is a number about the mount (RUN-02 §6).
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
AETOX=$ROOT/bin/aetox-rt
NODE=$ROOT/.tools/node/bin/node
OUT=$ROOT/.aetox-rt/tmp/matrix
HOME_BENCH=${HOME:-/root}/aetox-bench
mkdir -p "$OUT" "$HOME_BENCH"

median() { sort -n | awk '{ a[NR] = $1 } END { if (NR == 0) { print 0 } else if (NR % 2) { printf "%.1f", a[(NR + 1) / 2] } else { printf "%.1f", (a[NR / 2] + a[NR / 2 + 1]) / 2 } }'; }

ms_since() { # $1 = start in nanoseconds
  echo $(( ($(date +%s%N) - $1) / 1000000 ))
}

# The corpus needs its dependency tree, and svelte is a pnpm symlink: `cp -r`
# copies a link with nothing behind it and every file then fails to resolve.
# The whole tree is 622 MB over 9p (~10 min), so this copies the packages the
# compiler imports (RUN-01 §1) and nothing else; a missing one shows up as
# module:not-found in the corpus log, which is a red row, not a slow one.
CORPUS_PKGS="svelte acorn esrap estree-walker is-reference locate-character magic-string zimmerframe estree aria-query axobject-query @jridgewell"
copy_corpora() {
  local fw=${1:?frontend node_modules} p
  mkdir -p "$HOME_BENCH/node_modules"
  for p in $CORPUS_PKGS; do
    [ -e "$HOME_BENCH/node_modules/$p" ] || cp -aL "$fw/$p" "$HOME_BENCH/node_modules/$p" 2>/dev/null
  done
}

FAMILIES=$OUT/families.txt
: >"$FAMILIES"

# ---- family 1: one-shot cold start (the CLI, a file, exit) ----------------
# The shape of `aetox-rt run x` and `node x` typed by hand or by a script.
one_shot() { # $1 = binary label, $2.. = command
  local label=$1
  shift
  local times=$OUT/oneshot-$label.txt
  : >"$times"
  for _ in $(seq 10); do
    local t0
    t0=$(date +%s%N)
    "$@" >/dev/null 2>&1
    ms_since "$t0" >>"$times"
  done
  printf '%s\t%s\n' "$label" "$(median <"$times")" >>"$FAMILIES"
}
cp fixtures/ts/empty.ts "$HOME_BENCH/empty.ts"
one_shot aetox-run "$AETOX" run "$HOME_BENCH/empty.ts"
one_shot node-run "$NODE" "$HOME_BENCH/empty.ts"

# ---- family 2 and 3: many files in one host, and a compile-heavy job -------
# aetox: one host, a fresh isolate per file, per-file median from the report.
# node: one process per file, the model every runner uses for isolation.
many_files() { # $1 = corpus dir, $2 = label, $3 = file count
  local dir=$1 label=$2 n=$3
  local t0 wall
  t0=$(date +%s%N)
  # The corpus imports its siblings under node_modules, so the tree is granted:
  # without it every file is a denied read and the row measures the gate.
  "$AETOX" test --allow-fs="$HOME_BENCH" "$dir" >"$OUT/many-$label.json" 2>"$OUT/many-$label.err"
  wall=$(ms_since "$t0")
  local a_pass a_fail
  a_pass=$(grep -c '"ok":true' "$OUT/many-$label.json")
  a_fail=$(grep -c '"ok":false' "$OUT/many-$label.json")
  if [ "$a_fail" -ne 0 ]; then
    printf 'aetox-%s\tFAILED\t%s\t%s (ok %s, failed %s — a cost from a failing corpus is not a number)\n' \
      "$label" "$wall" "0" "$a_pass" "$a_fail" >>"$FAMILIES"
    return
  fi
  local a_med a_peak
  a_med=$(grep -o '"ms":[0-9.]*' "$OUT/many-$label.json" | cut -d: -f2 | median)
  a_peak=$(grep -o '"peak_rss_mb":[0-9]*' "$OUT/many-$label.json" | tail -1 | cut -d: -f2)
  printf 'aetox-%s\t%s\t%s\t%s\n' "$label" "${a_med:-0}" "$wall" "$a_peak" >>"$FAMILIES"
  local times=$OUT/many-$label-node.txt
  : >"$times"
  local f
  # The same file set the runtime discovers: every .js under the corpus, not
  # only the ones at its top level.
  find "$dir" -name '*.js' -type f | sort | while read -r f; do
    t0=$(date +%s%N)
    "$NODE" "$f" >/dev/null 2>&1
    ms_since "$t0" >>"$times"
  done
  printf 'node-%s\t%s\t%s\t%s\n' "$label" "$(median <"$times")" "0" "0" >>"$FAMILIES"
}

FW=${AETOX_FRONTEND:-}
if [ -z "$FW" ]; then
  for c in /mnt/d/Aetox/Aetox/desktop/frontend/node_modules "$ROOT/node_modules"; do
    [ -d "$c/svelte/src/compiler" ] && FW=$c && break
  done
fi
if [ -n "$FW" ]; then
  copy_corpora "$FW"
  many_files "$HOME_BENCH/node_modules/svelte/src/compiler" svelte "$(ls "$HOME_BENCH/node_modules/svelte/src/compiler"/*.js | wc -l)"
  many_files "$HOME_BENCH/node_modules/aria-query" aria "$(ls "$HOME_BENCH/node_modules/aria-query"/*.js | wc -l)"
else
  printf 'skip\tmany-files\t0\t0\n' >>"$FAMILIES"
fi

# ---- family 4: a body-heavy job (20 components, 258 modules) --------------
compile() { # $1 = label, $2.. = command
  local label=$1
  shift
  local t0 wall
  t0=$(date +%s%N)
  "$@" >"$OUT/compile-$label.out" 2>"$OUT/compile-$label.err"
  wall=$(ms_since "$t0")
  printf '%s\t%s\n' "$label" "$wall" >>"$FAMILIES"
}
compile aetox-compile "$AETOX" run --allow-fs="$ROOT" --timeout=120s fixtures/svelte/compile.mjs
compile node-compile "$NODE" fixtures/svelte/compile.mjs

# ---- family 5: eight jobs at once, the multi-agent case -------------------
# AETOX-RT-CORE §6: eight isolates beside eight node processes, whole-tree
# peak RSS. The floor corpus (no imports) is used, so the row is about what a
# job costs rather than about a module graph, and both sides run every file of
# it. Whole tree on both sides: measure.py sums the CLI, its hosts and every
# child, so the eight-host row and the eight-process row are the same measure.
eight_jobs() { # $1 = corpus dir, $2 = label
  local dir=$1 label=$2 n
  find "$dir" -name '*.js' -type f | sort >"$OUT/eight-$label.list"
  n=$(wc -l <"$OUT/eight-$label.list")
  if [ "$n" -eq 0 ]; then
    printf 'skip\t8-concurrent-%s\t0\t0\n' "$label" >>"$FAMILIES"
    return
  fi
  # node: eight processes over one eighth of the same list each, started
  # together, so the peak is eight node processes alive at once.
  cat >"$OUT/eight-node-$label.sh" <<'EOS'
#!/usr/bin/env bash
set -u
node=$1
list=$2
for i in 0 1 2 3 4 5 6 7; do
  ( awk -v i="$i" 'NR % 8 == i' "$list" | while read -r f; do "$node" "$f" >/dev/null 2>&1; done ) &
done
wait
EOS
  python3 verify/measure.py --out "$OUT/eight-aetox-$label.json" -- \
    "$AETOX" test --workers=8 --allow-fs="$HOME_BENCH" "$dir" \
    >"$OUT/eight-aetox-$label.log" 2>&1
  python3 verify/measure.py --out "$OUT/eight-node-$label.json" -- \
    bash "$OUT/eight-node-$label.sh" "$NODE" "$OUT/eight-$label.list" \
    >"$OUT/eight-node-$label.log" 2>&1
  printf '8-concurrent-%s\taetox\t%s\t%s\n' "$label" \
    "$(grep -o '"wall_ms": [0-9.]*' "$OUT/eight-aetox-$label.json" | cut -d' ' -f2)" \
    "$(grep -o '"peak_rss_mb": [0-9.]*' "$OUT/eight-aetox-$label.json" | cut -d' ' -f2)" >>"$FAMILIES"
  printf '8-concurrent-%s\tnode\t%s\t%s\n' "$label" \
    "$(grep -o '"wall_ms": [0-9.]*' "$OUT/eight-node-$label.json" | cut -d' ' -f2)" \
    "$(grep -o '"peak_rss_mb": [0-9.]*' "$OUT/eight-node-$label.json" | cut -d' ' -f2)" >>"$FAMILIES"
}

if [ -d "$HOME_BENCH/node_modules/aria-query" ]; then
  eight_jobs "$HOME_BENCH/node_modules/aria-query" aria
fi

printf 'family\tper_file_ms\twall_ms\tpeak_mb\n'
sed 's/\t/ /g' "$FAMILIES"
