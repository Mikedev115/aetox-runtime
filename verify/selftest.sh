#!/usr/bin/env bash
# Proves the judge itself discriminates: every case feeds verify/probe.py a
# synthetic aetox-rt output whose right answer is known, and asserts PASS/FAIL.
# A parser that says yes to everything would pass no case here.
#
#   bash verify/selftest.sh
set -u
cd "$(dirname "$0")/.."
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
OK=0
BAD=0

check() { # $1=label $2=P|F  $3..=probe.py args
  local label=$1 want=$2 out rc
  shift 2
  out=$(python3 verify/probe.py "$@" 2>&1)
  rc=$?
  if { [ "$want" = P ] && [ $rc -eq 0 ]; } || { [ "$want" = F ] && [ $rc -ne 0 ]; }; then
    OK=$((OK + 1))
    printf 'ok   %-22s %s\n' "$label" "$out"
  else
    BAD=$((BAD + 1))
    printf 'BAD  %-22s want %s got rc=%s: %s\n' "$label" "$want" "$rc" "$out"
  fi
}

# ------------------------------------------------------------ F2
printf '%s\n' '{"v":0,"ev":"ready"}' '{"v":0,"ev":"job.start","id":1}' \
  '{"v":0,"ev":"out","id":1,"text":"hello from aetox-runtime"}' \
  '{"v":0,"ev":"job.result","id":1,"ok":true,"ms":12,"peak_heap_mb":9}' >"$T/f2a"
check f2-run-pass P f2-run "$T/f2a" 0
printf '%s\n' '{"v":0,"ev":"job.result","id":1,"ok":false,"ms":12}' >"$T/f2b"
check f2-run-fail F f2-run "$T/f2b" 0
printf '%s\n' '{"v":0,"ev":"job.error","id":1,"code":"TypeError","message":"boom on line 3","loc":{"file":"fixtures/ts/throws.ts","line":3,"col":7},"ms":4}' >"$T/f2c"
check f2-throws-pass P f2-throws "$T/f2c" 1
printf '%s\n' '{"v":0,"ev":"job.error","id":1,"code":"TypeError","message":"x","loc":{"file":"fixtures/ts/throws.ts","line":2,"col":7},"ms":4}' >"$T/f2d"
check f2-throws-line2 F f2-throws "$T/f2d" 1
check f2-throws-exit0 F f2-throws "$T/f2c" 0

# ------------------------------------------------------------ F3
printf '%s\n' '{"ev":"report","total":10,"passed":10,"failed":0}' >"$T/f3a"
check f3-pass P f3 "$T/f3a" 0 10
printf '%s\n' '{"ev":"report","total":9,"passed":9,"failed":0}' >"$T/f3b"
check f3-short-total F f3 "$T/f3b" 0 10

# ------------------------------------------------------------ F4 (real corpus listing)
{
  for f in fixtures/strip/a*.ts; do printf '{"ev":"test.pass","file":"%s","ms":3}\n' "$f"; done
  printf '%s\n' '{"ev":"test.fail","file":"fixtures/strip/r01-enum.ts","ms":2,"code":"unsupported-syntax:enum","message":"enum is not supported","loc":{"file":"fixtures/strip/r01-enum.ts","line":1,"col":1}}'
  printf '%s\n' '{"ev":"test.fail","file":"fixtures/strip/r02-namespace.ts","ms":2,"code":"unsupported-syntax:namespace","message":"namespace is not supported","loc":{"file":"fixtures/strip/r02-namespace.ts","line":1,"col":1}}'
  printf '%s\n' '{"ev":"test.fail","file":"fixtures/strip/r03-paramprop.ts","ms":2,"code":"unsupported-syntax:parameter-property","message":"parameter properties are not supported","loc":{"file":"fixtures/strip/r03-paramprop.ts","line":2,"col":15}}'
  printf '%s\n' '{"ev":"test.fail","file":"fixtures/strip/r04-decorator.ts","ms":2,"code":"unsupported-syntax:decorator","message":"decorators are not supported","loc":{"file":"fixtures/strip/r04-decorator.ts","line":2,"col":1}}'
  printf '%s\n' '{"ev":"report","total":16,"passed":12,"failed":4}'
} >"$T/f4a"
check f4-pass P f4 "$T/f4a" 1 fixtures/strip
sed 's/unsupported-syntax:namespace/unsupported-syntax:something/' "$T/f4a" >"$T/f4b"
check f4-wrong-word F f4 "$T/f4b" 1 fixtures/strip
sed 's/"loc":{"file":"fixtures\/strip\/r03-paramprop.ts","line":2,"col":15}/"loc":{"file":"out.js","line":0,"col":0}/' "$T/f4a" >"$T/f4c"
check f4-wrong-loc F f4 "$T/f4c" 1 fixtures/strip

# ------------------------------------------------------------ F5
printf '%s\n' '{"ev":"report","total":12,"passed":12,"failed":0}' >"$T/f5a"
check f5-pass P f5 "$T/f5a" 0 12
printf '%s\n' '{"ev":"report","total":12,"passed":11,"failed":1}' >"$T/f5b"
check f5-one-red F f5 "$T/f5b" 0 12

# ------------------------------------------------------------ F6
printf '%s\n' \
  '{"ev":"test.fail","file":"fixtures/perm/net.ts","ms":4,"code":"denied: net example.com","loc":{"file":"fixtures/perm/net.ts","line":1}}' \
  '{"ev":"test.fail","file":"fixtures/perm/fs.ts","ms":3,"code":"denied: fs /etc/hostname","loc":{"file":"fixtures/perm/fs.ts","line":2}}' \
  '{"ev":"test.fail","file":"fixtures/perm/env.ts","ms":5,"code":"denied: env AETOX_SECRET_TOKEN","loc":{"file":"fixtures/perm/env.ts","line":1}}' \
  '{"ev":"report","total":3,"passed":0,"failed":3}' >"$T/f6a"
check f6-pass P f6 "$T/f6a" 1 3
sed 's/"ms":5/"ms":250/' "$T/f6a" >"$T/f6b"
check f6-slow F f6 "$T/f6b" 1 3
grep -v env.ts "$T/f6a" >"$T/f6c"
check f6-two-only F f6 "$T/f6c" 1 3

# ------------------------------------------------------------ F7
{
  for i in 01 02 03 04 05 06 07 08 09; do
    printf '{"ev":"test.pass","file":"fixtures/budget/%s-pass.ts","ms":9}\n' "$i"
  done
  printf '%s\n' '{"ev":"test.killed","file":"fixtures/budget/zz-rss-hog.ts","reason":"rss","ms":120}'
  printf '%s\n' '{"ev":"report","total":10,"passed":9,"failed":1,"mechanism":"watchdog"}'
} >"$T/f7a"
check f7-pass P f7 "$T/f7a" 1 10
sed 's/"mechanism":"watchdog"/"mechanism":""/' "$T/f7a" >"$T/f7b"
check f7-no-mechanism F f7 "$T/f7b" 1 10
sed 's/"reason":"rss"/"reason":"timeout"/' "$T/f7a" >"$T/f7c"
check f7-wrong-reason F f7 "$T/f7c" 1 10

# ------------------------------------------------------------ F9
{
  for i in $(seq -w 1 19); do
    printf '{"ev":"test.pass","file":"fixtures/isolation/%s-case.ts","ms":2}\n' "$i"
  done
  printf '%s\n' '{"ev":"test.killed","file":"fixtures/isolation/zz-endless.ts","reason":"timeout","ms":1000}'
  printf '%s\n' '{"ev":"report","total":20,"passed":19,"failed":1,"timeout":1,"hosts":1}'
} >"$T/f9a"
check f9-pass P f9 "$T/f9a" 1 20
sed 's/"hosts":1/"hosts":2/' "$T/f9a" >"$T/f9b"
check f9-two-hosts F f9 "$T/f9b" 1 20

# ------------------------------------------------------------ F11
printf '%s\n' '{"ev":"test","file":"fixtures/pkg/pkg.ts","ok":true}' '{"ev":"report","total":1,"passed":1,"failed":0}' >"$T/f11a"
check f11-pass P f11 "$T/f11a" 0 1
printf '%s\n' '{"ev":"report","total":1,"passed":0,"failed":1}' >"$T/f11b"
check f11-passed0 F f11 "$T/f11b" 0 1
printf '%s\n' '{"ev":"report","total":2,"passed":2,"failed":0}' >"$T/f11c"
check f11-total2 F f11 "$T/f11c" 0 1
# stdout is judged by check.sh from `run`, never by probe f11 from `test`
printf '%s\n' '{"ev":"out","id":1,"text":"pkg: xabc"}' >"$T/f11-run-ok"
python3 verify/probe.py stdout "$T/f11-run-ok" "$T/f11-run-ok.out" >/dev/null 2>&1
printf '%s\n' '{"ev":"out","id":1,"text":"pkg: other"}' >"$T/f11-run-bad"
python3 verify/probe.py stdout "$T/f11-run-bad" "$T/f11-run-bad.out" >/dev/null 2>&1
if cmp -s "$T/f11-run-ok.out" fixtures/golden/fixtures/pkg/pkg.ts.out &&
  ! cmp -s "$T/f11-run-bad.out" fixtures/golden/fixtures/pkg/pkg.ts.out; then
  OK=$((OK + 1)); printf 'ok   %-22s %s\n' f11-stdout-cmp "run stdout compared to golden, 1/1 passed"
else
  BAD=$((BAD + 1)); printf 'BAD  %-22s %s\n' f11-stdout-cmp "golden cmp did not discriminate"
fi

# ------------------------------------------------------------ transforms
printf '%s\n' '{"ev":"job.result","ok":true,"ms":12,"loc":{"line":3}}' '{"ev":"out","text":"x"}' >"$T/norm-in"
python3 verify/probe.py normalize "$T/norm-in" "$T/norm-out" >/dev/null 2>&1
if ! grep -q '"ms"' "$T/norm-out" && grep -q '"loc":{"line":3}' "$T/norm-out"; then
  OK=$((OK + 1)); printf 'ok   %-22s %s\n' norm-ms-stripped "$(cat "$T/norm-out" | tr '\n' ' ')"
else
  BAD=$((BAD + 1)); printf 'BAD  %-22s ms still present: %s\n' norm-ms-stripped "$(cat "$T/norm-out")"
fi

printf '%s\n' '{"ev":"report","total":3,"passed":3,"wall_ms":12.5,"peak_rss_mb":88.1,"peak_heap_mb":9,"hosts":1}' >"$T/norm2-in"
python3 verify/probe.py normalize "$T/norm2-in" "$T/norm2-out" >/dev/null 2>&1
if grep -q '"wall_ms"' "$T/norm2-out" || grep -q '"peak_rss_mb"' "$T/norm2-out" ||
  grep -q '"peak_heap_mb"' "$T/norm2-out"; then
  BAD=$((BAD + 1)); printf 'BAD  %-22s timing/rss kept: %s\n' norm-drops-timing "$(cat "$T/norm2-out")"
elif ! grep -q '"hosts":1' "$T/norm2-out"; then
  BAD=$((BAD + 1)); printf 'BAD  %-22s hosts dropped: %s\n' norm-keeps-hosts "$(cat "$T/norm2-out")"
else
  OK=$((OK + 1)); printf 'ok   %-22s %s\n' norm-drops-timing "$(cat "$T/norm2-out")"
fi

printf '%s\n' '{"v":0,"ev":"ready"}' '{"v":0,"ev":"out","id":1,"text":"one"}' \
  '{"v":0,"ev":"out","id":1,"text":""}' '{"v":0,"ev":"out","id":1,"text":"three"}' \
  '{"v":0,"ev":"job.result","id":1,"ok":true,"ms":1}' >"$T/std-in"
printf 'one\n\nthree\n' >"$T/std-want"
python3 verify/probe.py stdout "$T/std-in" "$T/std-out" >/dev/null 2>&1
if cmp -s "$T/std-out" "$T/std-want"; then
  OK=$((OK + 1)); printf 'ok   %-22s %s bytes, empty line kept\n' stdout-rebuild "$(wc -c <"$T/std-out")"
else
  BAD=$((BAD + 1)); printf 'BAD  %-22s got %s\n' stdout-rebuild "$(od -c "$T/std-out" | head -2 | tr '\n' ' ')"
fi

printf -- '---\nselftest: %s ok, %s bad\n' "$OK" "$BAD"
[ "$BAD" -eq 0 ]
