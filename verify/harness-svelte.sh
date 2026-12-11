#!/usr/bin/env bash
# F18 — every .svelte component of the harness frontend, compiled by node and
# by aetox-rt on the same preprocessed bytes, compared line for line.
#
#   bash verify/harness-svelte.sh            check (preprocess, node ×2, runtime, golden)
#   bash verify/harness-svelte.sh --write    recreate fixtures/harness-svelte/golden.txt
#   bash verify/harness-svelte.sh --root DIR harness frontend (default /mnt/d/Aetox/Aetox/desktop/frontend)
#
# Exit: 0 pass, 1 fail, 3 no harness tree on this machine (nothing was proven).
#
# Why the preprocess runs once, on node: every component here carries
# <script lang="ts">, and svelte's compiler does not read TypeScript. The
# harness strips it with svelte-preprocess (the TypeScript compiler); our build
# strips it with esbuild. Those two produce different JavaScript, so comparing
# compilers across them would compare strippers. Both runtimes therefore compile
# the SAME stripped bytes, and this line answers one question: does the runtime
# compile what node compiles, byte for byte. The strip itself is proven by F14
# (pages built and booted) and the bundle tests, not here.
#
# The golden is per file and small — "<rel> <bytes> <sha256>" plus a count and a
# digest — because the driver prints the whole compiled module for every file
# (285 modules, megabytes) and a stored copy of that is not a fixture anyone can
# read. The live comparison is still full text; the golden is the tripwire for
# "the harness or the compiler changed under us".
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
FRONT=${AETOX_HARNESS_FRONTEND:-/mnt/d/Aetox/Aetox/desktop/frontend}
NODE=$ROOT/.tools/node/bin/node
AETOX=$ROOT/bin/aetox-rt
# The work tree lives on ext4, not on the repo's drive: 285 compiled modules are
# ~10 MB, and a write of that to /mnt/d (9p) took a minute by itself. Only the
# source is read from the harness tree; everything written here is local.
WB=${AETOX_HARNESS_BENCH:-${HOME:-/root}/aetox-harness-svelte}
TMP=$WB/tmp
GOLD=$ROOT/fixtures/harness-svelte/golden.txt
MODE=check

while [ $# -gt 0 ]; do
  case "$1" in
    --write) MODE=write ;;
    --root) shift; FRONT=$1 ;;
    *) echo "harness-svelte: unknown arg $1" >&2; exit 2 ;;
  esac
  shift
done

SRC=$FRONT/src
if [ ! -d "$SRC" ]; then
  printf 'harness-svelte: not run — no harness frontend at %s\n' "$SRC"
  exit 3
fi
[ -x "$NODE" ] || { printf 'harness-svelte: %s is not executable\n' "$NODE"; exit 2; }

rm -rf "$TMP"
mkdir -p "$TMP/pre" "$WB"
# The drivers import 'svelte/compiler' and 'svelte-preprocess' by name, so they
# resolve from the harness's own tree — the version the app really builds with,
# not the store's. A link, never a copy (RUN-01 F11 uses the same shape).
ln -s "$FRONT/node_modules" "$TMP/node_modules"
cp verify/harness-svelte-pre.mjs verify/harness-svelte-compile.mjs "$TMP/"

# ---- pause: preprocess once, on node, with the frontend as cwd so the
# harness's tsconfig is the one svelte-preprocess reads.
PRE=$( cd "$FRONT" && "$NODE" "$TMP/harness-svelte-pre.mjs" "$SRC" "$TMP/pre" 2>"$TMP/pre.err" )
prc=$?
if [ "$prc" -ne 0 ]; then
  printf 'harness-svelte: preprocessing failed (exit %s): %s\n' "$prc" "$(tail -3 "$TMP/pre.err" | tr '\n' ' ')"
  exit 1
fi
total=$(printf '%s' "$PRE" | sed -n 's/^preprocessed //p')

# ---- the node side, twice: the comparison is only worth something if the
# reference is the same on two runs.
"$NODE" "$TMP/harness-svelte-compile.mjs" "$TMP/pre" >"$TMP/node-1.out" 2>"$TMP/node-1.err"
n1=$?
"$NODE" "$TMP/harness-svelte-compile.mjs" "$TMP/pre" >"$TMP/node-2.out" 2>"$TMP/node-2.err"
n2=$?
if [ "$n1" -ne 0 ] || [ "$n2" -ne 0 ]; then
  printf 'harness-svelte: node failed (exit %s/%s): %s\n' "$n1" "$n2" "$(tail -3 "$TMP/node-1.err" | tr '\n' ' ')"
  exit 1
fi
if ! cmp -s "$TMP/node-1.out" "$TMP/node-2.out"; then
  printf 'harness-svelte: node is not deterministic — two runs of the same tree differ\n'
  exit 1
fi

# ---- the golden: one line per file, small enough to read in a diff.
golden_now() {
  local line rel body sum bytes
  while IFS= read -r line; do
    case "$line" in
      digest\ *) continue ;;
    esac
    rel=${line%% *}
    body=${line#* }
    sum=$(printf '%s' "$body" | sha256sum | cut -d' ' -f1)
    bytes=$(printf '%s' "$body" | wc -c)
    printf '%s %s %s\n' "$rel" "$bytes" "$sum"
  done <"$TMP/node-1.out"
  printf 'files %s\n' "$(grep -vc '^digest ' "$TMP/node-1.out")"
  printf 'digest %s\n' "$(sha256sum <"$TMP/node-1.out" | cut -d' ' -f1)"
}
golden_now >"$TMP/golden.now"

if [ "$MODE" = write ]; then
  mkdir -p "$(dirname "$GOLD")"
  cp "$TMP/golden.now" "$GOLD"
  printf 'harness-svelte: wrote %s (%s files, %s)\n' "$GOLD" "$total" "$(tail -1 "$TMP/golden.now")"
  exit 0
fi

[ -f "$GOLD" ] || { printf 'harness-svelte: %s is missing (run --write first)\n' "$GOLD"; exit 1; }
if ! cmp -s "$TMP/golden.now" "$GOLD"; then
  d=$(diff "$GOLD" "$TMP/golden.now" | grep -m1 '^[<>]')
  printf 'harness-svelte: GOLDEN-DRIFT — the harness or svelte changed; first difference: %s\n' "$d"
  exit 1
fi

# ---- the runtime side. probe.py rebuilds the job's stdout from the protocol
# (ev:"out"), the same reader F12/F13 use, so a difference here is a difference
# in the compiled bytes and not in how the CLI wraps them.
[ -x "$AETOX" ] || { printf 'harness-svelte: %s is not executable\n' "$AETOX"; exit 1; }
timeout 600 "$AETOX" run --json --allow-fs="$TMP" --allow-fs="$FRONT/node_modules" \
  --timeout=300s --max-heap=512MB "$TMP/harness-svelte-compile.mjs" "$TMP/pre" \
  >"$TMP/rt.json" 2>"$TMP/rt.err"
rc=$?
python3 verify/probe.py stdout "$TMP/rt.json" "$TMP/rt.out" >/dev/null 2>&1
if [ "$rc" -ne 0 ]; then
  printf 'harness-svelte: the runtime exited %s: %s\n' "$rc" "$(tail -3 "$TMP/rt.err" | tr '\n' ' ')"
  exit 1
fi

if cmp -s "$TMP/node-1.out" "$TMP/rt.out"; then
  printf 'harness-svelte: %s/%s identical — node %s and aetox-rt on svelte %s\n' \
    "$total" "$total" "$($NODE --version)" \
    "$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$FRONT/node_modules/svelte/package.json" | head -1)"
  exit 0
fi

at=$(awk 'NR==FNR{a[FNR]=$0;next} $0!=a[FNR]{print FNR; exit}' "$TMP/node-1.out" "$TMP/rt.out")
rel=$(sed -n "${at}p" "$TMP/node-1.out" | cut -d' ' -f1)
printf 'harness-svelte: DIFFERS first at line %s (%s) — node %s bytes, runtime %s bytes\n' \
  "$at" "${rel:-?}" "$(wc -c <"$TMP/node-1.out")" "$(wc -c <"$TMP/rt.out")"
exit 1
