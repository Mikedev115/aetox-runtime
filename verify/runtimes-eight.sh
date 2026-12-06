#!/usr/bin/env bash
# Eight processes at once over one file list, each taking every eighth line: the
# node/bun/deno side of family "eight" in verify/runtimes.sh.
set -u
bin=$1
list=$2
shift 2
for i in 0 1 2 3 4 5 6 7; do
  ( awk -v i="$i" 'NR % 8 == i' "$list" | while read -r f; do "$bin" "$@" "$f" >/dev/null 2>&1; done ) &
done
wait
