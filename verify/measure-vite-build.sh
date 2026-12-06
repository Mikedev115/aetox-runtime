#!/usr/bin/env bash
# Measures the vite build of the harness frontend the way ours is measured:
# wall clock around the whole build, and the summed RSS of every node process
# sampled every 100 ms (the tree sampler loses node when npx reparents it).
set -u
FE=/mnt/d/Aetox/Aetox/desktop/frontend
LOG=/tmp/vite-build-measure.log
cd "$FE" || exit 1
rm -rf dist
start=$(date +%s%N)
npx vite build >"$LOG" 2>&1 &
pid=$!
peak=0
while kill -0 "$pid" 2>/dev/null; do
  rss=$(ps -eo rss=,args= | awk '/node/ && !/awk/ {s+=$1} END{print s+0}')
  [ "$rss" -gt "$peak" ] && peak=$rss
  sleep 0.1
done
wait "$pid"
rc=$?
end=$(date +%s%N)
echo "wall_ms=$(((end - start) / 1000000)) peak_mb=$((peak / 1024)) exit=$rc"
tail -2 "$LOG"
