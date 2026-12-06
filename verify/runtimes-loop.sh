#!/usr/bin/env bash
# One file per process, the model node, bun and deno use for a directory: the
# same file list aetox-rt runs in one host (verify/runtimes.sh, family "floor").
set -u
bin=$1
list=$2
shift 2
while read -r f; do "$bin" "$@" "$f" >/dev/null 2>&1; done <"$list"
