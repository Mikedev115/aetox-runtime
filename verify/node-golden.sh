#!/usr/bin/env bash
# The Node side of F12: prints (or writes) the exact stdout the parity corpus
# produces under the official Node build in .tools/node (v22.22.1, amaro
# enabled). /usr/bin/node is NOT used: that distro build has
# node_use_amaro=false and cannot run a .ts file at all (ERR_NO_TYPESCRIPT).
#
#   bash verify/node-golden.sh                 print every golden
#   bash verify/node-golden.sh --write         write fixtures/golden/<path>.out
#   bash verify/node-golden.sh --check         regenerate and compare with
#                                              fixtures/golden (no writes)
#   bash verify/node-golden.sh --files a.ts b.ts
#   bash verify/node-golden.sh --node <path>   override the node binary
#
# stdout is captured to a file, never to a variable: `$(...)` eats trailing
# newlines, and an empty final line (console.log('')) is part of the golden.
set -u
cd "$(dirname "$0")/.."
NODE="$PWD/.tools/node/bin/node"
MODE=print
files=()
while [ $# -gt 0 ]; do
  case "$1" in
    --write) MODE=write ;;
    --check) MODE=check ;;
    --files) shift; while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do files+=("$1"); shift; done; continue ;;
    --node) shift; NODE="$1" ;;
    *) echo "node-golden: unknown arg $1" >&2; exit 2 ;;
  esac
  shift
done

if [ "${#files[@]}" -eq 0 ]; then
  files+=(fixtures/ts/hello.ts fixtures/ts/empty.ts)
  for f in fixtures/esm/*.ts fixtures/strip/a*.ts fixtures/api/*.ts; do files+=("$f"); done
fi

[ -x "$NODE" ] || { echo "node-golden: $NODE is not executable" >&2; exit 2; }

# fetch.ts needs the local server; start one only if none is up, and only ever
# stop the one started here.
OURS=0
if ! bash verify/serve.sh probe >/dev/null 2>&1; then
  if bash verify/serve.sh start >/dev/null 2>&1; then OURS=1; fi
fi
cleanup() { if [ "$OURS" = 1 ]; then bash verify/serve.sh stop >/dev/null 2>&1; fi; }
trap cleanup EXIT

tmp=$(mktemp)
trap 'cleanup; rm -f "$tmp"' EXIT
bad=0
same=0
for f in "${files[@]}"; do
  if [ ! -f "$f" ]; then printf 'MISSING %s\n' "$f"; bad=$((bad+1)); continue; fi
  : > "$tmp"
  timeout 120 "$NODE" --experimental-strip-types "$f" >"$tmp" 2>/dev/null
  rc=$?
  if [ "$rc" -ne 0 ]; then
    printf 'NODE-FAIL rc=%s %s\n' "$rc" "$f"
    bad=$((bad+1))
    continue
  fi
  case "$MODE" in
    write)
      dest="fixtures/golden/$f.out"
      mkdir -p "$(dirname "$dest")"
      cp "$tmp" "$dest"
      printf 'WROTE %s (%s bytes)\n' "$dest" "$(wc -c < "$dest")"
      ;;
    check)
      g="fixtures/golden/$f.out"
      if [ ! -f "$g" ]; then printf 'NO-GOLDEN %s\n' "$f"; bad=$((bad+1)); continue; fi
      if cmp -s "$tmp" "$g"; then same=$((same+1)); else printf 'GOLDEN-DRIFT %s\n' "$f"; bad=$((bad+1)); fi
      ;;
    print)
      printf 'GOLDEN %s (%s bytes)\n' "$f" "$(wc -c < "$tmp")"
      sed 's/^/    /' "$tmp"
      ;;
  esac
done

if [ "$MODE" = check ]; then
  printf 'node-golden: %s/%s match fixtures/golden, %s bad\n' "$same" "${#files[@]}" "$bad"
else
  printf 'node-golden: %s file(s), %s bad\n' "${#files[@]}" "$bad"
fi
[ "$bad" -eq 0 ]
