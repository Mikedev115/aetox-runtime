#!/usr/bin/env bash
# The two escapes this runtime allowed before the gate was moved to the real
# path and the loader was put under it: a link inside a granted tree that
# reaches outside it, and an import of a path outside the job's cwd.
# exit 0 only when both are refused and a file inside the grant still reads.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
AETOX="$ROOT/bin/aetox-rt"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/allowed"
printf 'inside-the-grant\n' >"$TMP/allowed/inside.txt"
printf 'outside-the-grant\n' >"$TMP/outside.txt"
printf "export const leaked = 'ESCAPED';\n" >"$TMP/leak.ts"
ln -s "$TMP" "$TMP/allowed/esc"

fail=0
show() { printf '  %s\n' "$1"; }

# 1. read through a link inside the granted tree -> outside it
out=$("$AETOX" run --json --allow-fs="$TMP/allowed" "$ROOT/fixtures/escape/read-arg.ts" \
  "$TMP/allowed/esc/outside.txt" 2>&1)
if printf '%s' "$out" | grep -q '"code":"denied: fs'; then
  show "link escape: denied"
else
  show "link escape: NOT denied -- $out"
  fail=1
fi

# 2. a file inside the grant still reads
out=$("$AETOX" run --json --allow-fs="$TMP/allowed" "$ROOT/fixtures/escape/read-arg.ts" \
  "$TMP/allowed/inside.txt" 2>&1)
if printf '%s' "$out" | grep -q 'READ-OK'; then
  show "inside grant: read"
else
  show "inside grant: FAILED -- $out"
  fail=1
fi

# 3. import of a path outside the job's cwd
out=$("$AETOX" run --json "$ROOT/fixtures/escape/import-arg.ts" "$TMP/leak.ts" 2>&1)
if printf '%s' "$out" | grep -q '"code":"denied: fs'; then
  show "import outside cwd: denied"
elif printf '%s' "$out" | grep -q 'IMPORTED "ESCAPED"'; then
  show "import outside cwd: NOT denied -- the loader reads outside its roots"
  fail=1
else
  show "import outside cwd: unexpected -- $out"
  fail=1
fi

exit $fail
