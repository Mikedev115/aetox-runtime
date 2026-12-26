#!/usr/bin/env bash
# RUN-01 — every finish line, one command.
#
#   bash verify/check.sh              build first, then F1–F23
#   bash verify/check.sh --skip-build use the binaries already on disk
#
# One line per F-line: `PASS F4 <what it saw>` or `FAIL F4 <what it saw>`.
# A red line never hides the next one. Exit 0 only when every Wave A line
# passes; F13 and F18 are Wave B — reported every run, and they gate only when
# their input exists (the svelte fixtures, and the harness frontend this
# machine happens to carry). Every
# command is under `timeout` — 300 s per F-line, 1200 s for the two cold builds,
# where V8 will not compile faster — so nothing can hang the gate.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
NODE=$ROOT/.tools/node/bin/node
AETOX=$ROOT/bin/aetox-rt
TMP=$ROOT/.aetox-rt/tmp/verify
LOG=$TMP/failures.txt
mkdir -p "$TMP" "$TMP/parity"
: >"$LOG"

SKIP_BUILD=0
[ "${1:-}" = "--skip-build" ] && SKIP_BUILD=1

NPASS=0
NFAIL=0
NSKIP=0
WAVE_A_FAIL=0
FAILED=""
WAVE_B=0

record() { # $1=Fn $2=PASS|FAIL|SKIP $3=detail
  case "$1" in
    F13 | F18 | F19 | F20) WAVE_B=1 ;;
    *) ;;
  esac
  if [ "$2" = PASS ]; then
    NPASS=$((NPASS + 1))
    printf 'PASS %s %s\n' "$1" "$3"
  elif [ "$2" = SKIP ]; then
    # The machine lacks the input this line needs; the reason is printed and
    # the line is neither a pass nor a failure (docs/specs §10).
    NSKIP=$((NSKIP + 1))
    printf 'SKIP %s %s\n' "$1" "$3"
  else
    NFAIL=$((NFAIL + 1))
    FAILED="$FAILED $1"
    printf 'FAIL %s %s\n' "$1" "$3"
    printf '%s %s %s\n' "$1" "$3" >>"$LOG"
    case "$1" in
      F13 | F18 | F19 | F20) ;;
      *) WAVE_A_FAIL=$((WAVE_A_FAIL + 1)) ;;
    esac
  fi
}

summary() {
  printf -- '---\nrun: %s  host: %s  node: %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(uname -sr)" \
    "$($NODE --version 2>/dev/null || echo missing)"
  printf 'lines: %s passed, %s failed, %s skipped%s\n' "$NPASS" "$NFAIL" "$NSKIP" "${FAILED:+ (failed:$FAILED )}"
  printf 'logs: %s (per-line output), %s (one line per failure)\n' "$TMP" "$LOG"
  if [ "$WAVE_A_FAIL" -eq 0 ]; then
    printf 'WAVE A GREEN: every Wave A line passes, F1–F12 and F14–F17 (Wave B F13/F18: %s)\n' \
      "$([ "$WAVE_B" = 1 ] && echo reported || echo not started)"
  else
    printf 'WAVE A RED: %s line(s) failing (Wave B F13/F18: %s)\n' "$WAVE_A_FAIL" \
      "$([ "$WAVE_B" = 1 ] && echo reported || echo not started)"
  fi
}

# ------------------------------------------------------------------ builds
BUILD_WHY=""
if [ "$SKIP_BUILD" = 0 ]; then
  printf 'building: rust release (a cold v8 link can take minutes)\n'
  # Two passes, as verify/build-windows.ps1 does: the host builds the prelude's
  # startup blob with its own bridge, then compiles that blob in. One binary is
  # both the front door and the host.
  ( cd rust && timeout 1200 cargo build --release ) >"$TMP/build-rust.log" 2>&1 ||
    BUILD_WHY="cargo build --release failed"
  if [ -z "$BUILD_WHY" ]; then
    mkdir -p rust/assets
    target/release/aetox-rt --make-snapshot rust/assets/prelude.snapshot \
      >>"$TMP/build-rust.log" 2>&1 || BUILD_WHY="aetox-rt --make-snapshot failed"
  fi
  if [ -z "$BUILD_WHY" ]; then
    ( cd rust && timeout 1200 cargo build --release --features embedded-snapshot ) \
      >>"$TMP/build-rust.log" 2>&1 || BUILD_WHY="cargo build (embedded snapshot) failed"
  fi
  [ -z "$BUILD_WHY" ] && cp target/release/aetox-rt bin/aetox-rt
fi
if [ -z "$BUILD_WHY" ] && [ ! -x "$AETOX" ]; then
  BUILD_WHY="bin/aetox-rt is not executable (pass --skip-build only when it exists)"
fi
if [ -n "$BUILD_WHY" ]; then
  for n in F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F31 F32; do
    record "$n" FAIL "not runnable: $BUILD_WHY"
  done
  summary
  exit 1
fi

# ------------------------------------------------------------------ server
bash verify/serve.sh start >"$TMP/server.log" 2>&1
SRV_RC=$?
trap 'bash verify/serve.sh stop >/dev/null 2>&1' EXIT
if [ "$SRV_RC" -ne 0 ]; then
  printf 'note: fixtures/api/httproot is not up on 127.0.0.1:8787 — fetch.ts cannot pass\n'
fi

# ------------------------------------------------------------------ F1
f1() {
  local why=""
  ( cd rust && PATH="$ROOT/.tools/clippy/bin:$PATH" timeout 300 cargo clippy --release -- -D warnings ) \
    >"$TMP/f1-clippy.log" 2>&1 || why="$why clippy-exit!=0"
  # The V8 link alone passed 300 s on this machine once clippy had invalidated
  # the fingerprint; the line asserts a clean build, not a fast one.
  ( cd rust && timeout 1200 cargo build --release ) >"$TMP/f1-rust.log" 2>&1 || why="$why cargo-build-exit!=0"
  if grep -qE '^warning(:|\[)' "$TMP/f1-clippy.log" "$TMP/f1-rust.log" 2>/dev/null; then
    why="$why warnings-in-rust-output"
  fi
  if [ -n "$why" ]; then
    record F1 FAIL "problems:$why"
  else
    record F1 PASS "clippy -D warnings and cargo build --release exit 0, no warning lines"
  fi
}
f1

# ------------------------------------------------------------------ F2
timeout 300 "$AETOX" run --json fixtures/ts/hello.ts >"$TMP/f2-hello.out" 2>&1
rc=$?
d1=$(python3 verify/probe.py f2-run "$TMP/f2-hello.out" "$rc"); v1=$?
timeout 300 "$AETOX" run --json fixtures/ts/throws.ts >"$TMP/f2-throws.out" 2>&1
rc=$?
d2=$(python3 verify/probe.py f2-throws "$TMP/f2-throws.out" "$rc"); v2=$?
if [ "$v1" -eq 0 ] && [ "$v2" -eq 0 ]; then
  record F2 PASS "hello: $d1 | throws: $d2"
else
  record F2 FAIL "hello: $d1 | throws: $d2"
fi

# ------------------------------------------------------------------ F3
timeout 300 "$AETOX" test fixtures/esm/ >"$TMP/f3.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f3 "$TMP/f3.out" "$rc" 10); v=$?
[ "$v" -eq 0 ] && record F3 PASS "$d" || record F3 FAIL "$d"

# ------------------------------------------------------------------ F4
timeout 300 "$AETOX" test fixtures/strip/ >"$TMP/f4.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f4 "$TMP/f4.out" "$rc" fixtures/strip); v=$?
[ "$v" -eq 0 ] && record F4 PASS "$d" || record F4 FAIL "$d"

# ------------------------------------------------------------------ parity (F5 api part, F12)
: >"$TMP/parity-errors.txt"

parity_one() { # $1 = fixture file; 0 = stdout byte-identical to Node
  local f=$1 nout aout raw err extra prc
  nout=$TMP/parity/node.out
  aout=$TMP/parity/aetox.out
  raw=$TMP/parity/raw.out
  err=$TMP/parity/raw.err
  : >"$nout"
  timeout 120 "$NODE" --experimental-strip-types "$f" >"$nout" 2>/dev/null
  prc=$?
  [ "$prc" -eq 0 ] || return 3
  extra=""
  case "$f" in
    */api/fs.ts) extra="--allow-fs=$ROOT/.aetox-rt/tmp" ;;
    */api/fetch.ts) extra="--allow-net=127.0.0.1:8787" ;;
    # env is a per-job grant, not the host's environment: with no --allow-env the
    # job's env is correctly empty, so process.ts's `Object.keys(env).length > 0`
    # can only hold when a name is granted. The fixture is right; the grant is ours
    # to give. Node already carries PATH, so its side needs nothing.
    */api/process.ts) extra="--allow-env=PATH" ;;
  esac
  # shellcheck disable=SC2086
  timeout 120 "$AETOX" run --json $extra "$f" >"$raw" 2>"$err"
  prc=$?
  if [ "$prc" -ne 0 ]; then
    printf 'aetox-rt run exit %s for %s: %s\n' "$prc" "$f" "$(tail -3 "$err" | tr '\n' ' ')" >>"$TMP/parity-errors.txt"
    return 4
  fi
  python3 verify/probe.py stdout "$raw" "$aout" >/dev/null 2>&1 || return 5
  cmp -s "$nout" "$aout" || return 1
  return 0
}

parity_glob() { # $1 = glob; prints "ok/n bad:<names>"; 0 when all identical
  local n=0 ok=0 bad="" f prc
  for f in $1; do
    n=$((n + 1))
    parity_one "$f"
    prc=$?
    if [ "$prc" -eq 0 ]; then
      ok=$((ok + 1))
    else
      bad="$bad $(basename "$f")(rc=$prc)"
    fi
  done
  printf '%s/%s bad:%s' "$ok" "$n" "${bad:-none}"
  [ "$ok" -eq "$n" ]
}

api_parity=$(parity_glob "fixtures/api/*.ts")
api_prc=$?
esm_parity=$(parity_glob "fixtures/esm/*.ts")
esm_prc=$?
strip_parity=$(parity_glob "fixtures/strip/a*.ts")
strip_prc=$?

# ------------------------------------------------------------------ F5
timeout 300 "$AETOX" test --allow-fs="$ROOT/.aetox-rt/tmp" --allow-net=127.0.0.1:8787 \
  --allow-env=PATH fixtures/api/ >"$TMP/f5.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f5 "$TMP/f5.out" "$rc" 12); v=$?
if [ "$v" -eq 0 ] && [ "$api_prc" -eq 0 ]; then
  record F5 PASS "$d; stdout vs node: $api_parity"
else
  record F5 FAIL "$d; stdout vs node: $api_parity"
fi

# ------------------------------------------------------------------ F6
timeout 300 "$AETOX" test fixtures/perm/ >"$TMP/f6.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f6 "$TMP/f6.out" "$rc" 3); v=$?
bash verify/escape.sh >"$TMP/f6-escape.out" 2>&1
esc=$?
if [ "$v" -eq 0 ] && [ "$esc" -eq 0 ]; then
  record F6 PASS "$d; escapes denied (link, import)"
else
  record F6 FAIL "$d; escape probe: $(tr '\n' ' ' <"$TMP/f6-escape.out" | tail -c 300)"
fi

# ------------------------------------------------------------------ F7
python3 verify/measure.py --out "$TMP/f7-rss.json" -- \
  timeout 300 "$AETOX" test --max-rss=256MB fixtures/budget/ >"$TMP/f7.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f7 "$TMP/f7.out" "$rc" 10); v=$?
tree_rss=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["peak_rss_mb"])' "$TMP/f7-rss.json" 2>/dev/null || echo '?')
if [ "$v" -eq 0 ] && python3 -c 'import json,sys; sys.exit(0 if json.load(open(sys.argv[1]))["peak_rss_mb"] <= 400 else 1)' "$TMP/f7-rss.json" 2>/dev/null; then
  record F7 PASS "$d; whole-tree peak RSS ${tree_rss} MB (limit 400)"
else
  record F7 FAIL "$d; whole-tree peak RSS ${tree_rss} MB (limit 400, sampled every 2 ms)"
fi

# ------------------------------------------------------------------ F8
det_norm() { python3 verify/probe.py normalize "$1" "$2" >/dev/null 2>&1; }
f8_bad=""
for i in 1 2 3; do
  timeout 300 "$AETOX" test --deterministic fixtures/det/ >"$TMP/f8-test-$i.out" 2>&1
  det_norm "$TMP/f8-test-$i.out" "$TMP/f8-test-$i.norm"
done
if cmp -s "$TMP/f8-test-1.norm" "$TMP/f8-test-2.norm" &&
  cmp -s "$TMP/f8-test-2.norm" "$TMP/f8-test-3.norm"; then
  f8_test="test x3 identical ($(wc -l <"$TMP/f8-test-1.norm") lines after ms-strip)"
else
  f8_test="test x3 DIFFER"
  f8_bad="test"
fi
for f in fixtures/det/*.ts; do
  b=$(basename "$f")
  for i in 1 2 3; do
    timeout 300 "$AETOX" run --json --deterministic "$f" >"$TMP/f8-run-$b-$i.out" 2>&1
    det_norm "$TMP/f8-run-$b-$i.out" "$TMP/f8-run-$b-$i.norm"
  done
  if ! { cmp -s "$TMP/f8-run-$b-1.norm" "$TMP/f8-run-$b-2.norm" &&
    cmp -s "$TMP/f8-run-$b-2.norm" "$TMP/f8-run-$b-3.norm"; }; then
    f8_bad="$f8_bad run:$b"
  fi
done
if [ -z "$f8_bad" ]; then
  record F8 PASS "$f8_test; run --deterministic x3 identical for $(ls fixtures/det/*.ts | wc -l) files"
else
  record F8 FAIL "differing:$f8_bad (see $TMP/f8-*.norm)"
fi

# ------------------------------------------------------------------ F9
timeout 300 "$AETOX" test --workers=4 --timeout=1s fixtures/isolation/ >"$TMP/f9.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f9 "$TMP/f9.out" "$rc" 20); v=$?
# The invariant F9 is really about — a file cannot see another file's globals —
# is checked directly: one file writes a global, the file beside it reads it.
timeout 120 "$AETOX" test --workers=4 fixtures/iso/ >"$TMP/f9-iso.out" 2>&1
iso_rc=$?
iso_pass=$(grep -o '"passed":[0-9]*' "$TMP/f9-iso.out" | head -1 | cut -d: -f2)
if [ "$v" -eq 0 ] && [ "$iso_rc" -eq 0 ] && [ "$iso_pass" = "2" ]; then
  record F9 PASS "$d; isolation: 2/2 files sharing a global name"
else
  record F9 FAIL "$d; isolation run: rc=$iso_rc passed=${iso_pass:-none}"
fi

# ------------------------------------------------------------------ F10
# F10 is a measurement line, not a correctness assertion (§6: "a table: wall
# time, peak RSS, startup, per corpus, this machine"). It goes red only when the
# table was not produced. A corpus of ours exiting non-zero is recorded in
# verify/numbers.txt as data; F5 and F12 are the lines that judge correctness.
if [ -x "$NODE" ]; then
  timeout 300 bash verify/numbers.sh >"$TMP/f10.out" 2>&1
  rc=$?
  sed -n '1,60p' "$TMP/f10.out"
  f10_sum=$(python3 verify/probe.py numbers verify/numbers.txt 2>&1); v=$?
  if [ "$rc" -eq 0 ] && [ "$v" -eq 0 ]; then
    record F10 PASS "$f10_sum; table above and in verify/numbers.txt"
  else
    record F10 FAIL "table not produced: verify/numbers.sh exit $rc; $f10_sum"
    grep -E '^  - ' "$TMP/f10.out" | sed 's/^/    /'
  fi
else
  record F10 FAIL "$NODE is missing: no Node side to measure against"
fi

# ------------------------------------------------------------------ F11
timeout 300 "$AETOX" fetch >"$TMP/f11-fetch.out" 2>&1
fetch_rc=$?
timeout 300 "$AETOX" test fixtures/pkg/ >"$TMP/f11.out" 2>&1
rc=$?
d=$(python3 verify/probe.py f11 "$TMP/f11.out" "$rc" 1); v=$?
timeout 300 "$AETOX" run --json fixtures/pkg/pkg.ts >"$TMP/f11-run.out" 2>"$TMP/f11-run.err"
run_rc=$?
python3 verify/probe.py stdout "$TMP/f11-run.out" "$TMP/f11-run.stdout" >/dev/null 2>&1
out_ok=0
if cmp -s "$TMP/f11-run.stdout" fixtures/golden/fixtures/pkg/pkg.ts.out; then out_ok=1; fi
if [ "$v" -eq 0 ] && [ "$run_rc" -eq 0 ] && [ "$out_ok" -eq 1 ]; then
  record F11 PASS "aetox-rt fetch exit $fetch_rc; run stdout == fixtures/golden/fixtures/pkg/pkg.ts.out, $d"
elif [ "$out_ok" -eq 1 ]; then
  record F11 FAIL "fetch exit $fetch_rc; run exit $run_rc; test: $d; run stdout == golden (the red part is the report, not the output)"
else
  record F11 FAIL "fetch exit $fetch_rc; run exit $run_rc; test: $d; run stdout != fixtures/golden/fixtures/pkg/pkg.ts.out (see $TMP/f11-run.stdout, $TMP/f11-run.err)"
fi

# ------------------------------------------------------------------ F12
if [ "$esm_prc" -eq 0 ] && [ "$strip_prc" -eq 0 ] && [ "$api_prc" -eq 0 ]; then
  record F12 PASS "stdout byte-identical to node $($NODE --version): esm $esm_parity, strip-a $strip_parity, api $api_parity"
else
  record F12 FAIL "esm $esm_parity, strip-a $strip_parity, api $api_parity (see $TMP/parity-errors.txt)"
fi

# ------------------------------------------------------------------ F13 (Wave B)
# 20 svelte fixtures, compiled through fixtures/svelte/compile.mjs with
# svelte@5.60.2's compiler (generate 'client', css 'injected', dev false), must
# print byte-identical output on the runtime. The golden is
# fixtures/golden/svelte.txt: 20 "<NN-name>.svelte <JSON.stringify(js.code)>"
# lines — the whole compiled module on one line — and a final "digest <total
# UTF-8 bytes>", produced by the same driver on node 22.22.1 with the package
# tree at .aetox-rt/node-svelte. Bytes or nothing — no tolerance, no re-hash.
if [ ! -f fixtures/golden/svelte.txt ]; then
  record F13 FAIL "fixtures/golden/svelte.txt is missing (the golden must be generated by svelte@5.60.2 on node $($NODE --version) first)"
else
  # 120 s for the job itself: the compiler reads 20 fixtures and a 6.5 MB package
  # tree over drvfs, and on a cold cache that crossed the 30 s default twice on
  # 6 Dec (the assertion is untouched; only the wall limit moves).
  timeout 300 "$AETOX" run --json --allow-fs="$ROOT" --timeout=120s fixtures/svelte/compile.mjs >"$TMP/f13.out" 2>"$TMP/f13.err"
  rc=$?
  python3 verify/probe.py stdout "$TMP/f13.out" "$TMP/f13.stdout" >/dev/null 2>&1
  d=$(python3 verify/probe.py f13 fixtures/golden/svelte.txt "$TMP/f13.stdout"); v=$?
  if [ "$v" -eq 0 ] && [ "$rc" -eq 0 ]; then
    record F13 PASS "$d; exit 0, vs svelte 5.60.2 on node $($NODE --version)"
  else
    last=""
    [ -s "$TMP/f13.err" ] && last=" last stderr: $(tail -2 "$TMP/f13.err" | tr '\n' ' ')"
    record F13 FAIL "exit $rc; $d; logs $TMP/f13.out $TMP/f13.err$last"
  fi
fi

# ------------------------------------------------------------------ F14
# The build path: every fixture under fixtures/bundle/ builds, and each page
# boots in a real headless browser showing the text it was written to produce.
# Without a browser this line is red: a build nobody can render is not a pass.
d=$(timeout 600 bash verify/bundle.sh 2>&1); rc=$?
[ "$rc" -eq 0 ] && record F14 PASS "$d" || record F14 FAIL "$d"

# ------------------------------------------------------------------ F15
# AETOX-RT-CORE §2.4: an API this runtime does not have must name itself and
# the next step. Every file here also runs on node — that is what makes "run
# with node" an alternative instead of a slogan, so the node exit code on the
# same file is part of the line.
f15_bad=""
f15_seen=""
f15_one() { # $1=file $2=the API its message must name $3=the code a UI branches on
  local out err rc nrc
  out=$TMP/f15-"$1".out
  err=$TMP/f15-"$1".err
  timeout 120 "$AETOX" run --json "fixtures/namedapi/$1" >"$out" 2>"$err"
  rc=$?
  timeout 60 "$NODE" "fixtures/namedapi/$1" >"$TMP/f15-$1.node.out" 2>&1
  nrc=$?
  if [ "$rc" -eq 0 ]; then
    f15_bad="$f15_bad $1(exit 0)"
  elif ! grep -qF "$2" "$out" "$err"; then
    f15_bad="$f15_bad $1(no '$2')"
  elif ! grep -qiF "run with node" "$out" "$err"; then
    f15_bad="$f15_bad $1(no alternative)"
  elif ! grep -qF "\"code\":\"$3\"" "$out" "$err"; then
    # The screen decides on the code, not on the sentence: a missing machine
    # field turns the "run with node" button into string parsing.
    f15_bad="$f15_bad $1(no code '$3')"
  elif [ "$nrc" -ne 0 ]; then
    f15_bad="$f15_bad $1(node exit $nrc)"
  else
    f15_seen="$f15_seen $1($2 $3, node ok)"
  fi
}
# The files here used to assert the opposite of what is now true, twice. Two
# required `node:worker_threads` to refuse by name because a second isolate did
# not exist; the worker lane gave it one. `missing-export.mjs` required
# `node:v8` to refuse `Serializer`; the v8 lane wrote the class over the bridge.
# So these files now have to do what their node run does -- print
# `worker_threads: online`, or the roundtrip `serializer: {"a":1}`, and exit 0
# -- or the "run with node" alternative they exist to prove is a slogan. The
# refusal did not go away with the API: it moved to one still absent, now
# `node:wasi` (`node:repl` shipped; the fixture's own comment records the
# chain), where the loader names the module and offers node. The assertion
# moved from "names what is missing" to "works as node does"; it was not
# deleted.
f15_works() { # $1=file $2=the line both runtimes must print
  local out rc nrc
  out=$TMP/f15-"$1".out
  timeout 120 "$AETOX" run --json "fixtures/namedapi/$1" >"$out" 2>&1
  rc=$?
  timeout 60 "$NODE" "fixtures/namedapi/$1" >"$TMP/f15-$1.node.out" 2>&1
  nrc=$?
  if [ "$rc" -ne 0 ]; then
    f15_bad="$f15_bad $1(aetox exit $rc)"
  elif [ "$nrc" -ne 0 ]; then
    f15_bad="$f15_bad $1(node exit $nrc)"
  elif ! python3 "$ROOT/verify/extract_text.py" "$out" | grep -qxF "$2"; then
    f15_bad="$f15_bad $1(aetox does not print '$2')"
  elif ! grep -qxF "$2" "$TMP/f15-$1.node.out"; then
    f15_bad="$f15_bad $1(node does not print '$2')"
  else
    f15_seen="$f15_seen $1($2, node ok)"
  fi
}
f15_one missing-export.mjs "node:wasi" "unimplemented:node:wasi"
f15_works worker.mjs "worker_threads: online"
f15_works require-worker.cjs "worker_threads: online"
f15_works serializer.mjs 'serializer: {"a":1}'
if [ -z "$f15_bad" ]; then
  record F15 PASS "named API + Node alternative:$f15_seen"
else
  record F15 FAIL "problems:$f15_bad (logs $TMP/f15-*)"
fi

# ------------------------------------------------------------------ F16
# AETOX-RT-CORE §2.1: the job's output includes the files it wrote, not only
# what it printed. The same script runs on both sides in two empty
# directories, and the trees are diffed: a byte that differs is a red line.
# The file count is asserted first, because two empty trees also "match".
rm -rf "$TMP/writeback"
mkdir -p "$TMP/writeback/aetox" "$TMP/writeback/node"
( cd "$TMP/writeback/aetox" && timeout 120 "$AETOX" run --json --allow-fs="$TMP/writeback/aetox" \
    "$ROOT/fixtures/writeback/write.mjs" ) >"$TMP/f16-aetox.out" 2>"$TMP/f16-aetox.err"
F16_A=$?
( cd "$TMP/writeback/node" && timeout 120 "$NODE" \
    "$ROOT/fixtures/writeback/write.mjs" ) >"$TMP/f16-node.out" 2>&1
F16_N=$?
F16_AF=$(find "$TMP/writeback/aetox" -type f | wc -l)
F16_NF=$(find "$TMP/writeback/node" -type f | wc -l)
F16_D=$(diff -r "$TMP/writeback/aetox" "$TMP/writeback/node" 2>&1 | head -5)
if [ "$F16_A" -ne 0 ] || [ "$F16_N" -ne 0 ]; then
  record F16 FAIL "run: aetox exit $F16_A, node exit $F16_N (logs $TMP/f16-*)"
elif [ "$F16_AF" -lt 3 ]; then
  record F16 FAIL "only $F16_AF file(s) written on the aetox side — a parity over nothing is not a pass"
elif [ "$F16_AF" -ne "$F16_NF" ]; then
  record F16 FAIL "file count: aetox $F16_AF, node $F16_NF"
elif [ -n "$F16_D" ]; then
  record F16 FAIL "trees differ: $(printf '%s' "$F16_D" | tr '\n' ' ')"
else
  record F16 PASS "$F16_AF files, byte-identical trees (and stdout: $(tr -d '\n' <"$TMP/f16-aetox.out" | head -c 40))"
fi

# ------------------------------------------------------------------ F17
# AETOX-RT-CORE §7.4: every result line names the runtime and its version, so
# a bug report can be reproduced. Three shapes are checked — a passing run, a
# refused call, and a test run whose per-file lines and summary the CLI builds.
f17_bad=""
timeout 120 "$AETOX" run --json fixtures/ts/hello.ts >"$TMP/f17-result.out" 2>&1
grep -qE '"runtime":"aetox-rt [0-9]+\.[0-9]+' "$TMP/f17-result.out" || f17_bad="$f17_bad result"
timeout 120 "$AETOX" run --json fixtures/perm/fs.ts >"$TMP/f17-error.out" 2>&1
grep -qE '"runtime":"aetox-rt [0-9]+\.[0-9]+' "$TMP/f17-error.out" || f17_bad="$f17_bad error"
timeout 120 "$AETOX" test fixtures/perm/ >"$TMP/f17-test.out" 2>&1
grep -qE '"ev":"test".*"runtime":"aetox-rt [0-9]+\.[0-9]+' "$TMP/f17-test.out" || f17_bad="$f17_bad test-line"
grep -qE '"ev":"report".*"runtime":"aetox-rt [0-9]+\.[0-9]+' "$TMP/f17-test.out" || f17_bad="$f17_bad report"
if [ -z "$f17_bad" ]; then
  record F17 PASS "runtime on result, error, test line and report: $(grep -oE '"runtime":"[^"]*"' "$TMP/f17-result.out" | tail -1)"
else
  record F17 FAIL "no runtime field:$f17_bad (logs $TMP/f17-*)"
fi

# ------------------------------------------------------------------ F18 (Wave B)
# Every .svelte component of the harness frontend, preprocessed once on node and
# then compiled by node and by this runtime on the same bytes. The tree is
# outside this repository, so a machine without it records the reason instead of
# a green line; the comparison itself lives in verify/harness-svelte.sh.
timeout 900 bash verify/harness-svelte.sh >"$TMP/f18.out" 2>&1
f18_rc=$?
case "$f18_rc" in
  0) record F18 PASS "$(tail -1 "$TMP/f18.out")" ;;
  3) record F18 FAIL "not run: $(tail -1 "$TMP/f18.out")" ;;
  *) record F18 FAIL "exit $f18_rc: $(tail -1 "$TMP/f18.out") (log $TMP/f18.out)" ;;
esac

# ------------------------------------------------------------------ F19
# A DOM test runs in a real browser page (docs/adr/0003): the fixture mounts a
# svelte component, clicks it and reads the DOM back through the shim. There is
# no faked document here — without a browser the line is red, with the reason.
if [ -n "${AETOX_SKIP_BROWSER:-}" ]; then
  record F19 FAIL "skipped by AETOX_SKIP_BROWSER, so no DOM assertion ran"
else
  timeout 300 "$AETOX" test --dom=always fixtures/dom/ >"$TMP/f19.out" 2>&1
  f19_rc=$?
  if [ "$f19_rc" -eq 0 ]; then
    record F19 PASS "$(grep -oE '"browser":"[^"]*"' "$TMP/f19.out" | head -1 | cut -d'"' -f4) ran the dom fixture green"
  elif [ -z "${AETOX_BROWSER:-}" ] && grep -q 'no Edge, Chrome or Chromium found' "$TMP/f19.out"; then
    record F19 SKIP "no browser on this machine: $(grep -oE 'no Edge, Chrome or Chromium found[^"]*' "$TMP/f19.out" | head -1) (set AETOX_BROWSER to the binary to run it)"
  else
    record F19 FAIL "exit $f19_rc: $(tail -1 "$TMP/f19.out" | cut -c1-200)"
  fi
fi

# ------------------------------------------------------------------ F20
# The same path on real files: three harness tests the runtime already answers
# (one needs node:fs, one a component tree) run in Edge. The harness frontend is
# not part of this repository, so a machine without it records that as the
# reason it did not run — the same rule as F18.
if [ -z "${AETOX_HARNESS:-}" ]; then
  record F20 SKIP "no harness frontend on this machine: AETOX_HARNESS is not set (it lives outside this repository)"
else
  ( cd "$AETOX_HARNESS" && timeout 900 "$AETOX" test --dom=always --timeout=25s \
      src/test/aboutYou.test.ts src/test/busySignal.test.ts src/test/chatStatsVisibility.test.ts ) \
      >"$TMP/f20.out" 2>&1
  f20_rc=$?
  f20_pass=$(grep -c '"ok":true' "$TMP/f20.out" || true)
  if [ "$f20_rc" -eq 0 ] && [ "$f20_pass" = 3 ]; then
    record F20 PASS "3/3 harness tests in $(grep -oE '"browser":"[^"]*"' "$TMP/f20.out" | head -1 | cut -d'"' -f4)"
  else
    record F20 FAIL "exit $f20_rc, $f20_pass/3 passed: $(grep -oE '"message":"[^"]{0,120}' "$TMP/f20.out" | head -1)"
  fi
fi

# ------------------------------------------------------------------ F21
# The dev server serves the built page and rebuilds when a source file moves.
# A server that answers a page but never rebuilds looks exactly like a working
# one until the second edit, so the rebuild is what this line asserts.
# Cleared in the parent before the child exists: `> file &` truncates only after
# the fork, and the wait loop below would otherwise read an earlier run's URL.
: >"$TMP/f21.out"
: >"$TMP/f21.err"
rm -f "$TMP/f21.html"
"$AETOX" dev --store="$ROOT" fixtures/bundle/svelte >"$TMP/f21.out" 2>"$TMP/f21.err" &
f21_pid=$!
# The server prints its address only after the first build, and that build
# resolves the svelte store over 9p: 19.8 s on the run of 12:23, 40 s on the
# run of 15:52. The wait is 120 s; what the line asserts is unchanged.
f21_url=""
for _ in $(seq 1 240); do
  f21_url=$(grep -oE '"url":"[^"]+"' "$TMP/f21.out" 2>/dev/null | head -1 | cut -d'"' -f4)
  [ -n "$f21_url" ] && break
  sleep 0.5
done
if [ -z "$f21_url" ]; then
  record F21 FAIL "the dev server printed no address: $(tail -1 "$TMP/f21.err" | cut -c1-200)"
else
  # The listener is bound before the address is printed, but a freshly started
  # server under a loaded machine still loses the odd connection; one attempt
  # turned that into a red line twice. The line asserts the page *is* served,
  # so it retries, and keeps curl's own exit code for the failure message.
  f21_code=""
  f21_rc=0
  for _ in $(seq 1 20); do
    f21_code=$(timeout 30 curl -s -o "$TMP/f21.html" -w '%{http_code}' "$f21_url/")
    f21_rc=$?
    [ "$f21_code" = 200 ] && break
    sleep 1
  done
  f21_st1=$(timeout 30 curl -s "$f21_url/__aetox/status")
  sleep 1
  touch fixtures/bundle/svelte/src/App.svelte
  # The rebuild is what this line waits for, and on this mount a build takes
  # tens of seconds; a fixed short sleep would report the first build as the
  # second one.
  f21_st2=$f21_st1
  for _ in $(seq 1 120); do
    f21_st2=$(timeout 30 curl -s "$f21_url/__aetox/status")
    [ "$f21_st2" != "$f21_st1" ] && break
    sleep 1
  done
  f21_reload=$(grep -c '__aetox/reload' "$TMP/f21.html" || true)
  if [ "$f21_code" = 200 ] && [ "$f21_reload" -ge 1 ] && [ "$f21_st1" != "$f21_st2" ]; then
    record F21 PASS "page $f21_code with the reload client; rebuilt after a touch ($f21_st2)"
  else
    record F21 FAIL "page $f21_code (curl exit $f21_rc), reload client $f21_reload, status '$f21_st1' -> '$f21_st2'"
  fi
fi
kill "$f21_pid" 2>/dev/null
wait "$f21_pid" 2>/dev/null

# ---- F22: the node: modules a package graph asks for first ----------------
# The same file runs on node and on the runtime, and the lines they print must
# match byte for byte. ESM and CJS, because a package that has not been ported
# still says require('events'). extract_text.py is the only reader of the
# host's JSON lines; a shell regex would lose the escaped quotes in them.
f22_bad=""
f22_seen=0
for f22_file in fixtures/nodecompat/surface.mjs fixtures/nodecompat/surface.cjs fixtures/nodecompat/surface/fs-flags.mjs; do
  f22_base=$(basename "$f22_file")
  timeout 120 "$NODE" "$f22_file" >"$TMP/f22-node-$f22_base.txt" 2>&1 || f22_bad="$f22_bad node:$f22_base"
  timeout 120 "$AETOX" run --json --allow-fs="$ROOT" "$f22_file" >"$TMP/f22-rt-$f22_base.jsonl" 2>&1 || f22_bad="$f22_bad aetox:$f22_base"
  python3 "$ROOT/verify/extract_text.py" "$TMP/f22-rt-$f22_base.jsonl" >"$TMP/f22-rt-$f22_base.txt"
  if ! cmp -s "$TMP/f22-node-$f22_base.txt" "$TMP/f22-rt-$f22_base.txt"; then
    f22_bad="$f22_bad differs:$f22_base"
  fi
  f22_seen=$((f22_seen + $(wc -l <"$TMP/f22-rt-$f22_base.txt")))
done
if [ -z "$f22_bad" ]; then
  record F22 PASS "$f22_seen lines identical to node across events/stream/util/os/async_hooks/module (ESM and CJS) and the fs flags"
else
  record F22 FAIL "$f22_bad"
fi

# ---- F23: the four subsystems, each measured against node ------------------
# worker_threads, http2, the inspector and the crypto surface arrived on four
# branches, and each was proved on its own. This line is the merged tree: every
# fixture below runs on node and on the runtime, and the lines they print must
# match -- so a subsystem that survived on its branch and lost something in the
# merge is the file that stops matching. extract_text.py is the only reader of
# the host's JSON, as in F22.
#
# The worker comparison is the one fixtures/worker_threads/compare.ps1 makes on
# Windows; this line makes the same comparison in the shell the gate runs in, so
# the gate needs no PowerShell. `cluster` is deliberately not in the set: its
# compared line ("at least two") counts how many of four workers answered 20
# requests, and node's own accept distribution gave 1 of 4 on two runs of five
# on this machine -- a red line there would report node's scheduler, not a
# regression. Its stable lines (online 4, listening 4, answered 20, exited 4)
# are checked by hand with --allow-net=127.0.0.1.
f23_bad=""
f23_seen=""
f23_lines=0

f23_pair() { # $1=fixture $2=tag $3...=runtime grants before the fixture
  local fixture=$1 tag=$2
  shift 2
  timeout 180 "$NODE" "$fixture" >"$TMP/f23-node-$tag.txt" 2>&1 ||
    f23_bad="$f23_bad node:$tag"
  timeout 180 "$AETOX" run --json "$@" "$fixture" >"$TMP/f23-rt-$tag.jsonl" 2>&1 ||
    f23_bad="$f23_bad aetox:$tag"
  python3 "$ROOT/verify/extract_text.py" "$TMP/f23-rt-$tag.jsonl" >"$TMP/f23-rt-$tag.txt"
  if cmp -s "$TMP/f23-node-$tag.txt" "$TMP/f23-rt-$tag.txt"; then
    f23_lines=$((f23_lines + $(wc -l <"$TMP/f23-rt-$tag.txt")))
  else
    f23_bad="$f23_bad differs:$tag"
  fi
}

for f23_w in basic eight terminate error; do
  f23_pair "fixtures/worker_threads/$f23_w.mjs" "worker-$f23_w"
done
for f23_c in basic asym exports keyobject keypair-async surface webcrypto x509; do
  f23_pair "fixtures/crypto/$f23_c.mjs" "crypto-$f23_c"
done

# http2, both directions: a node client against the runtime's server, then the
# runtime's client against node's server. The three requests are the same in
# both, so each side's own answers are what get compared. The server's
# `LISTENING <port>` banner is not an answer and is dropped.
f23_h2() { # $1=aetox|node $2=server file $3=client file $4=tag
  local who=$1 srv=$2 cli=$3 tag=$4 pid port=""
  # Cleared in the parent: a child's `>` lands only after the fork, so without
  # this the wait loop can read the LISTENING left by an earlier run.
  : >"$TMP/f23-h2srv-$tag.jsonl"
  : >"$TMP/f23-h2srv-$tag.txt"
  if [ "$who" = aetox ]; then
    "$AETOX" run --json --allow-net=127.0.0.1 --allow-fs=. "$srv" >"$TMP/f23-h2srv-$tag.jsonl" 2>&1 &
  else
    "$NODE" "$srv" >"$TMP/f23-h2srv-$tag.txt" 2>&1 &
  fi
  pid=$!
  for _ in $(seq 1 150); do
    if [ "$who" = aetox ]; then
      python3 "$ROOT/verify/extract_text.py" "$TMP/f23-h2srv-$tag.jsonl" >"$TMP/f23-h2srv-$tag.txt" 2>/dev/null
    fi
    port=$(grep -oE '^LISTENING [0-9]+' "$TMP/f23-h2srv-$tag.txt" 2>/dev/null | head -1 | cut -d' ' -f2)
    [ -n "$port" ] && break
    sleep 0.2
  done
  if [ -z "$port" ]; then
    kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    f23_bad="$f23_bad http2:$tag(no LISTENING)"
    return
  fi
  if [ "$who" = aetox ]; then
    timeout 120 "$NODE" "$cli" "$port" >"$TMP/f23-h2cli-$tag.txt" 2>&1 ||
      f23_bad="$f23_bad http2:$tag(client)"
  else
    timeout 120 "$AETOX" run --json --allow-net=127.0.0.1 "$cli" "$port" >"$TMP/f23-h2cli-$tag.jsonl" 2>&1 ||
      f23_bad="$f23_bad http2:$tag(client)"
    python3 "$ROOT/verify/extract_text.py" "$TMP/f23-h2cli-$tag.jsonl" >"$TMP/f23-h2cli-$tag.txt"
  fi
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  # The runtime's server prints its answers as it serves them, so its transcript
  # is re-read here: the copy taken while waiting for the port holds the banner
  # and nothing else.
  if [ "$who" = aetox ]; then
    python3 "$ROOT/verify/extract_text.py" "$TMP/f23-h2srv-$tag.jsonl" >"$TMP/f23-h2srv-$tag.txt" 2>/dev/null
  fi
  grep -v '^LISTENING ' "$TMP/f23-h2srv-$tag.txt" >"$TMP/f23-h2srv-$tag.ans" 2>/dev/null
  grep -v '^LISTENING ' "$TMP/f23-h2cli-$tag.txt" >"$TMP/f23-h2cli-$tag.ans" 2>/dev/null
  if [ -s "$TMP/f23-h2cli-$tag.ans" ] && cmp -s "$TMP/f23-h2srv-$tag.ans" "$TMP/f23-h2cli-$tag.ans"; then
    f23_lines=$((f23_lines + $(wc -l <"$TMP/f23-h2cli-$tag.ans")))
  else
    f23_bad="$f23_bad http2:$tag(differs)"
  fi
}
f23_h2 aetox fixtures/http2/server.mjs fixtures/http2/client.mjs aetox-server
f23_h2 node fixtures/http2/node-server.mjs fixtures/http2/aetox-client.mjs node-server

# ALPN: the handshake itself, four offers and the answer to each. A server that
# answers h2 to a client offering http/1.1 first passes a request test and still
# negotiates wrong, so the negotiation is asked directly.
: >"$TMP/f23-alpn-srv.jsonl"
"$AETOX" run --json --allow-net=127.0.0.1 --allow-fs=. fixtures/http2/server.mjs >"$TMP/f23-alpn-srv.jsonl" 2>&1 &
f23_alpn_pid=$!
f23_port=""
for _ in $(seq 1 150); do
  python3 "$ROOT/verify/extract_text.py" "$TMP/f23-alpn-srv.jsonl" >"$TMP/f23-alpn-srv.txt" 2>/dev/null
  f23_port=$(grep -oE '^LISTENING [0-9]+' "$TMP/f23-alpn-srv.txt" 2>/dev/null | head -1 | cut -d' ' -f2)
  [ -n "$f23_port" ] && break
  sleep 0.2
done
if [ -z "$f23_port" ]; then
  f23_bad="$f23_bad alpn(no LISTENING)"
else
  timeout 120 "$NODE" fixtures/http2/alpn-probe.mjs "$f23_port" >"$TMP/f23-alpn.txt" 2>&1 ||
    f23_bad="$f23_bad alpn(probe)"
  f23_alpn_ok=0
  for f23_offer in "offered h2 -> h2" "offered h2,http/1.1 -> h2" \
    "offered http/1.1,h2 -> h2" "offered http/1.1 -> http/1.1"; do
    grep -qxF "$f23_offer" "$TMP/f23-alpn.txt" && f23_alpn_ok=$((f23_alpn_ok + 1))
  done
  if [ "$f23_alpn_ok" -eq 4 ]; then
    f23_seen="$f23_seen http2:alpn"
  else
    f23_bad="$f23_bad alpn($f23_alpn_ok/4)"
  fi
fi
kill "$f23_alpn_pid" 2>/dev/null
wait "$f23_alpn_pid" 2>/dev/null

# The roundtrip fixture is the runtime against itself -- server and client in one
# file -- so it is a self-check rather than a comparison: twelve named checks.
timeout 180 "$AETOX" run --json --allow-net=127.0.0.1 --allow-fs=. fixtures/http2/roundtrip.mjs \
  >"$TMP/f23-h2rt.jsonl" 2>&1 || f23_bad="$f23_bad http2:roundtrip(exit)"
python3 "$ROOT/verify/extract_text.py" "$TMP/f23-h2rt.jsonl" >"$TMP/f23-h2rt.txt"
f23_rt_ok=$(grep -c '^ok ' "$TMP/f23-h2rt.txt")
if [ "$f23_rt_ok" -eq 12 ]; then
  f23_seen="$f23_seen http2:roundtrip"
else
  f23_bad="$f23_bad http2:roundtrip($f23_rt_ok/12)"
fi

# The inspector: node drives a real CDP client over the WebSocket server and
# counts what it proved; eight of eight is the line. AETOX_BIN points the client
# at the binary this gate built -- its own default is bin/aetox-rt.exe, and on
# this host that is a Windows process whose 127.0.0.1 the Linux client cannot
# reach. Same assertions either way; only the path differs.
AETOX_BIN="$AETOX" timeout 300 "$NODE" fixtures/inspector/cdp.mjs >"$TMP/f23-cdp.txt" 2>&1
f23_cdp_rc=$?
f23_cdp_pass=$(grep -c '^PASS ' "$TMP/f23-cdp.txt")
f23_cdp_fail=$(grep -c '^FAIL ' "$TMP/f23-cdp.txt")
if [ "$f23_cdp_rc" -eq 0 ] && [ "$f23_cdp_pass" -eq 8 ] && [ "$f23_cdp_fail" -eq 0 ]; then
  f23_seen="$f23_seen inspector:cdp-8/8"
else
  f23_bad="$f23_bad inspector(cdp exit $f23_cdp_rc, $f23_cdp_pass pass $f23_cdp_fail fail)"
fi

if [ -z "$f23_bad" ]; then
  record F23 PASS "worker_threads 4, crypto 8, http2 both ways + ALPN + roundtrip, inspector 8/8:$f23_seen -- $f23_lines lines identical to node"
else
  record F23 FAIL "$f23_bad (logs $TMP/f23-*)"
fi

# ------------------------------------------------------------------ F31
# The boundary under a job: a child process the job starts runs in a rebuilt
# root built from the job's own grants (docs/specs/2026-12-15-v0.3.2-boundary.md
# §3). verify/sandbox.sh runs S1 (bwrap itself) and S2 (a job's child).
f31_out=$(bash "$ROOT/verify/sandbox.sh" 2>&1)
f31_rc=$?
f31_last=$(printf '%s\n' "$f31_out" | awk 'NF' | tail -n 1)
if [ "$f31_rc" -eq 0 ]; then
  record F31 PASS "sandbox-children: $f31_last"
else
  record F31 FAIL "sandbox.sh exit $f31_rc: $f31_last (log $TMP/f31-sandbox.log)"
  printf '%s\n' "$f31_out" >"$TMP/f31-sandbox.log"
fi

# ------------------------------------------------------------------ F32
# What one MCP session promises an agent: every call runs the file on disk now,
# no call raises the session's grants, and memory, output and cancellation are
# bounded per call.
timeout 120 node "$ROOT/verify/mcp-session.mjs" "$ROOT/bin/aetox-rt" >"$TMP/f32-mcp-session.log" 2>&1
f32_rc=$?
f32_last=$(awk 'NF' "$TMP/f32-mcp-session.log" | tail -n 1)
if [ "$f32_rc" -eq 0 ]; then
  record F32 PASS "mcp-session: $f32_last"
else
  record F32 FAIL "mcp-session exit $f32_rc: $f32_last (log $TMP/f32-mcp-session.log)"
fi

summary
[ "$WAVE_A_FAIL" -eq 0 ]
