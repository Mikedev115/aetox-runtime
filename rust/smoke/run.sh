#!/usr/bin/env bash
# Smoke harness for aetox-rtd: feed protocol v0 lines, print what comes back.
# usage: run.sh <cwd> <entry> [heap_mb] [timeout_ms] [allow-json]
set -uo pipefail

ROOT=/mnt/d/Aetox/aetox-runtime
BIN=$ROOT/target/release/aetox-rtd
CWD=${1:-$ROOT}
ENTRY=${2:?entry required}
HEAP=${3:-64}
TIMEOUT=${4:-30000}
ALLOW=${5:-'{"fs":[],"net":[],"env":[]}'}

REQUEST=$(printf '{"v":0,"op":"job.start","id":1,"job":{"entry":"%s","cwd":"%s","argv":[],"env":{},"allow":%s,"limits":{"heap_mb":%s,"timeout_ms":%s}}}' \
  "$ENTRY" "$CWD" "$ALLOW" "$HEAP" "$TIMEOUT")

( printf '%s\n' "$REQUEST"; sleep "${SETTLE:-2}" ) | timeout 30 "$BIN"
