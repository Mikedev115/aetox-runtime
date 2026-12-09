#!/usr/bin/env bash
# The pool's numbers, in one command.
#
#   bash verify/prewarm.sh                       # pool check + single-file cost
#   bash verify/prewarm.sh /tmp/aetox-rt-base    # the same, side by side with an
#                                                # older build (interleaved, so a
#                                                # busy machine hits both)
#
# Part 1 and 2 are verify/prewarm.py (three jobs with and without `prewarm`).
# Part 3 is the rule the pool must not break: `aetox-rt run <one file>` may not
# get slower, so the same file is run 21 times and the median printed.
#
# Both binaries are copied to the local disk before they are timed. Started from
# /mnt/d, an 85 MB binary pays ~170 ms of 9p page-in that the same binary run
# from /tmp does not — measuring one of each measures the mount, not the code.
set -u
cd "$(dirname "$0")/.." || exit 2
BIN=${AETOX_RTD:-target/release/aetox-rt}
FILE=fixtures/ts/empty.ts
RUNS=21

TMPD=$(mktemp -d) || exit 2
trap 'rm -rf "$TMPD"' EXIT

# A copy of $1 inside $TMPD, echoed.
stage() {
  local p=$1 d=$2 name
  name=$(basename "$p")
  cp "$p" "$d/$name" || return 1
  echo "$d/$name"
}

# One median/min/p90 line from a column of ms values.
stat() {
  sort -n | awk -v b="$1" '{a[NR]=$1}
    END{printf "%-34s median %4d ms   min %3d   p90 %3d   n=%d\n", b, a[int(NR/2)+1], a[1], a[int(NR*0.9)], NR}'
}

single() {
  local b=$1 i s e
  for i in $(seq "$RUNS"); do
    s=$(date +%s%N)
    "$b" run "$FILE" >/dev/null 2>&1
    e=$(date +%s%N)
    echo $(( (e - s) / 1000000 ))
  done | stat "$b"
}

# Both binaries, one after the other in the same round: a machine that changes
# speed mid-measurement changes it for both.
interleave() {
  local a=$1 b=$2 i s e
  local fa fb
  fa=$TMPD/a || return 2
  fb=$TMPD/b || return 2
  : > "$fa"
  : > "$fb"
  for i in $(seq "$RUNS"); do
    s=$(date +%s%N); "$a" run "$FILE" >/dev/null 2>&1; e=$(date +%s%N)
    echo $(( (e - s) / 1000000 )) >> "$fa"
    s=$(date +%s%N); "$b" run "$FILE" >/dev/null 2>&1; e=$(date +%s%N)
    echo $(( (e - s) / 1000000 )) >> "$fb"
  done
  stat "$a" < "$fa"
  stat "$b" < "$fb"
  local ma mb
  ma=$(sort -n "$fa" | sed -n "$(( RUNS / 2 + 1 ))p")
  mb=$(sort -n "$fb" | sed -n "$(( RUNS / 2 + 1 ))p")
  awk -v a="$ma" -v b="$mb" 'BEGIN{printf "new/old = %.2fx (passes at 1.05)\n", b / a}'
}

if [ ! -x "$BIN" ]; then
  echo "FAIL no binary at $BIN (cargo build --release first)"
  exit 2
fi

echo "== no prewarm =="
python3 verify/prewarm.py --no-prewarm || echo "FAIL baseline run"

echo
echo "== prewarm n=2, cap 4 =="
python3 verify/prewarm.py --n=2 --cap=4
pool=$?

echo
echo "== single file: run $FILE (both binaries staged on local disk) =="
NEW=$(stage "$BIN" "$TMPD") || exit 2
if [ $# -ge 1 ] && [ -x "$1" ]; then
  OLD=$(stage "$1" "$TMPD") || exit 2
  interleave "$OLD" "$NEW"
else
  single "$NEW"
fi

exit $pool
