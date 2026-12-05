#!/usr/bin/env bash
# Run one entry per job through protocol v0 and print entry -> terminal event.
# usage: suite.sh <cwd> <heap_mb> <timeout_ms> <allow-json> <entry>...
set -uo pipefail
ROOT=/mnt/d/Aetox/aetox-runtime
BIN=$ROOT/target/release/aetox-rtd
CWD=$1
HEAP=$2
TIMEOUT=$3
ALLOW=$4
shift 4

for entry in "$@"; do
  req=$(printf '{"v":0,"op":"job.start","id":1,"job":{"entry":"%s","cwd":"%s","argv":[],"env":{},"allow":%s,"limits":{"heap_mb":%s,"timeout_ms":%s}}}' \
    "$entry" "$CWD" "$ALLOW" "$HEAP" "$TIMEOUT")
  out=$( ( printf '%s\n' "$req"; sleep "${SETTLE:-1.2}" ) | timeout 30 "$BIN" )
  echo "### $entry"
  echo "$out" | grep -v '"ev":"ready"' | grep -v '"ev":"job.start"'
done
