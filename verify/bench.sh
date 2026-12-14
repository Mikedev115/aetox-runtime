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

[ -x bin/aetox-rt ] || { echo "bench: bin/aetox-rt is not built (run bash verify/check.sh, or cargo build --release)" >&2; exit 2; }
cp bin/aetox-rt "$BIN/aetox-rt"
[ -x bin/esbuild ] && cp bin/esbuild "$BIN/esbuild"
[ -x .tools/node/bin/node ] && cp .tools/node/bin/node "$BIN/node"
[ -x /tmp/tools/bun-linux-x64/bun ] && cp /tmp/tools/bun-linux-x64/bun "$BIN/bun"
[ -x /tmp/tools/deno/deno ] && cp /tmp/tools/deno/deno "$BIN/deno"

cp fixtures/ts/empty.ts "$BENCH/repo/fixtures/ts/"
cp fixtures/svelte/compile.mjs fixtures/svelte/*.svelte "$BENCH/repo/fixtures/svelte/"

cargo build --release -p aetox-dev-tools --bin bench
cp target/release/bench "$BIN/bench"

args=(-repo "$BENCH/repo" -frontend "$BENCH" -aetox "$BIN/aetox-rt" -node "$BIN/node")
[ -x "$BIN/bun" ] && args+=(-bun "$BIN/bun")
[ -x "$BIN/deno" ] && args+=(-deno "$BIN/deno")
exec "$BIN/bench" "${args[@]}" "$@"
