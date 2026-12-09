#!/usr/bin/env bash
# The grant audit, in one command.
#
#   bash verify/audit.sh
#
# Two runs against the same log:
#   fixtures/audit/grants.mjs     three granted calls and two refused ones, so
#                                the file must hold exactly five decisions:
#                                3 allow, 2 deny, both denies with `rule:""`.
#   fixtures/audit/overwrite.mjs  a job that writes the log itself, holding
#                                `--allow-fs=*`. It must be refused with
#                                `denied: fs`, and the file must gain exactly
#                                one deny line with none of its earlier lines
#                                changed.
set -u
cd "$(dirname "$0")/.." || exit 2
BIN=${AETOX_RTD:-target/release/aetox-rt}
WORK=.aetox-rt/tmp/audit
LOG=$WORK/audit.jsonl
fail=0

say() { printf '%-6s %s\n' "$1" "$2"; }
ok() { say PASS "$1"; }
no() { say FAIL "$1"; fail=$((fail + 1)); }

if [ ! -x "$BIN" ]; then
  echo "FAIL no binary at $BIN (cargo build --release first)"
  exit 2
fi

rm -rf "$WORK"
mkdir -p "$WORK/granted"
printf 'hello audit\n' > "$WORK/granted/in.txt"
printf 'not granted\n' > "$WORK/outside.txt"
: > "$LOG"

# ---- 1: three allow, two deny ------------------------------------------
"$BIN" run --json --audit="$LOG" \
  --allow-fs="$PWD/$WORK/granted" --allow-env=AETOX_AUDIT_SEED \
  fixtures/audit/grants.mjs "$PWD/$WORK/granted" "$PWD/$WORK/outside.txt" \
  > "$WORK/grants.out" 2> "$WORK/grants.err"
rc=$?
[ $rc -eq 0 ] && ok "grants.mjs exit 0" || no "grants.mjs exit $rc: $(tail -2 "$WORK/grants.err")"

total=$(wc -l < "$LOG" | tr -d ' ')
allow=$(grep -c '"decision":"allow"' "$LOG")
deny=$(grep -c '"decision":"deny"' "$LOG")
empty=$(grep '"decision":"deny"' "$LOG" | grep -c '"rule":""')

[ "$total" = 5 ] && ok "5 decisions in the file" || no "$total decisions, wanted 5"
[ "$allow" = 3 ] && ok "3 allow" || no "$allow allow, wanted 3"
[ "$deny" = 2 ] && ok "2 deny" || no "$deny deny, wanted 2"
[ "$empty" = 2 ] && ok 'both deny lines carry "rule":""' || no "$empty deny lines carry \"rule\":\"\", wanted 2"

grep '"decision":"deny"' "$LOG" | sed 's/^/       /'

# ---- 2: a job cannot write the log -------------------------------------
cp "$LOG" "$WORK/before.jsonl"
"$BIN" run --json --audit="$LOG" --allow-fs='*' \
  fixtures/audit/overwrite.mjs "$PWD/$LOG" \
  > "$WORK/overwrite.out" 2> "$WORK/overwrite.err"
rc=$?
[ $rc -eq 0 ] && ok "overwrite.mjs exit 0" || no "overwrite.mjs exit $rc: $(tail -2 "$WORK/overwrite.err")"

if grep -q 'denied: fs ' "$WORK/overwrite.out"; then
  ok "the job was refused: $(grep -o 'denied: fs [^"]*' "$WORK/overwrite.out" | head -1)"
else
  no "the job was not refused: $(head -3 "$WORK/overwrite.out" | tr '\n' ' ')"
fi

now=$(wc -l < "$LOG" | tr -d ' ')
[ "$now" = 6 ] && ok "the log grew by exactly 1 (5 -> $now)" || no "the log holds $now lines, wanted 6"
if head -n 5 "$LOG" | cmp -s - "$WORK/before.jsonl"; then
  ok "the first 5 lines are untouched"
else
  no "an earlier line changed: the job rewrote the log"
fi
tail -n 1 "$LOG" | grep -q '"decision":"deny"' && ok "the new line is a deny" || no "the new line is not a deny"

# ---- the file, whole ----------------------------------------------------
echo "--- $LOG"
cat "$LOG"
[ $fail -eq 0 ] && exit 0 || exit 1
