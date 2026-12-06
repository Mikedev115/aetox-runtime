#!/usr/bin/env bash
# Runs test files through the runtime's own `test` verb — the path a person
# uses: each file is bundled, then run under the vitest shim. Prints one line
# per failing file and a final count. Names are given without .test.ts.
#
#   bash verify/tests-20.sh agentGallery beam chatQueue …
set -u
RT=/mnt/d/Aetox/aetox-runtime
FE=/mnt/d/Aetox/Aetox/desktop/frontend
cd "$FE" || exit 1

args=()
for f in "$@"; do
  args+=("src/test/$f.test.ts")
done

out=$("$RT/bin/aetox-rt" test --workers=1 "${args[@]}" 2>&1)
pass=$(printf '%s' "$out" | grep -c '"ev":"test".*"ok":true')
fail=$(printf '%s' "$out" | grep -c '"ev":"test".*"ok":false')
printf '%s' "$out" | grep '"ok":false' | cut -c1-160
echo "pass=$pass fail=$fail"
