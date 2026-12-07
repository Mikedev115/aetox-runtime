#!/usr/bin/env bash
# The four runtimes on one disk, on Linux. Every file this measures is copied to
# $HOME/aetox-bench (ext4) first: a corpus read through /mnt/d pays the 9p toll
# on every stat, and a ratio taken across two mounts is a ratio about the mounts.
#
#   bash verify/bench.sh                  every family
#   bash verify/bench.sh -only floor      one family (flags pass through)
#
# bun and deno are pointed at by path; a runtime that is absent prints "not on
# PATH" in its row instead of being guessed at.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
BENCH=${BENCH:-$HOME/aetox-bench}
BIN=$BENCH/bin
mkdir -p "$BIN" "$BENCH/repo/fixtures/ts" "$BENCH/repo/fixtures/svelte"

for f in bin/aetox-rt target/release/aetox-rtd; do
  [ -x "$f" ] || { echo "bench: $f is not built (run cargo build --release and go build -o bin/aetox-rt ./cmd/aetox-rt)" >&2; exit 2; }
done
cp bin/aetox-rt "$BIN/aetox-rt"
cp target/release/aetox-rtd "$BIN/aetox-rtd"
[ -x .tools/node/bin/node ] && cp .tools/node/bin/node "$BIN/node"
[ -x /tmp/tools/bun-linux-x64/bun ] && cp /tmp/tools/bun-linux-x64/bun "$BIN/bun"
[ -x /tmp/tools/deno/deno ] && cp /tmp/tools/deno/deno "$BIN/deno"

cp fixtures/ts/empty.ts "$BENCH/repo/fixtures/ts/"
cp fixtures/svelte/compile.mjs fixtures/svelte/*.svelte "$BENCH/repo/fixtures/svelte/"

go build -o "$BIN/bench" ./verify/bench

args=(-repo "$BENCH/repo" -frontend "$BENCH" -aetox "$BIN/aetox-rt" -node "$BIN/node")
[ -x "$BIN/bun" ] && args+=(-bun "$BIN/bun")
[ -x "$BIN/deno" ] && args+=(-deno "$BIN/deno")
exec "$BIN/bench" "${args[@]}" "$@"
