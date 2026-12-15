#!/usr/bin/env bash
# verify/sandbox.sh — can this machine prove a boundary, and does it hold?
#
#   bash verify/sandbox.sh            # needs bash and, on Linux, bubblewrap
#
# Ticket S1 of the compete-verify run. docs/ARENA.md §4 says the runtime has no
# OS sandbox of its own, and that a grant is a guardrail: an allowed job can read
# what the process can read. This gate asks whether the machine can do better,
# and then lets the kernel answer — a job inside a rebuilt root cannot read a
# file it was not given, and the same read outside prints it.
#
# One line per case: `PASS S1-a <what the command actually printed>` or
# `FAIL S1-a ...`. Nothing is inferred from silence: every case carries the
# command's own output on its line.
#
#   S1-a  a 0600 file the caller owns, outside the granted set, cannot be read
#   S1-b  the same file reads outside the sandbox (the control: the boundary is
#         the sandbox, not the file)
#   S1-c  a write outside the granted root fails, and the host file is unchanged
#   S1-d  a write and a read inside the granted root succeed, and the write is
#         on the host's disk afterwards
#   S1-e  a symlink inside the granted root does not reach the secret either
#   S1-f  the sandbox has no network: its only interface is a loopback
#   S1-a2 the DAC question, asked and answered honestly — see FINDING below
#
# Exit 0 only when every case passes; 1 when a case fails; 2 when this machine
# cannot be asked the question at all (no backend, or a scratch filesystem that
# ignores modes, which would make S1-a meaningless). A `FINDING` line in a
# passing run does not change the exit code: it names something the machine
# cannot put to the test, and the case line beside it says what was measured
# instead. A finding is not a red line, and it is never a pass.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
FIX=$ROOT/verify/fixtures/sandbox
LOG=$ROOT/.aetox-rt/compete/S1
mkdir -p "$LOG"

PASS=0
FAIL=0
FINDINGS=0
ok()   { PASS=$((PASS + 1)); printf 'PASS %s %s\n' "$1" "$2"; }
bad()  { FAIL=$((FAIL + 1)); printf 'FAIL %s %s\n' "$1" "$2"; }
note() { FINDINGS=$((FINDINGS + 1)); printf 'FINDING %s %s\n' "$1" "$2"; }
one()  { tr '\n' ' ' <"$1" | sed 's/  */ /g; s/ $//'; }

printf 'sandbox gate: %s\n' "$ROOT"
printf 'kernel: %s\n' "$(uname -srm)"
printf 'user:   %s (uid %s)\n' "$(id -un)" "$(id -u)"

# ------------------------------------------------------------------ preflight
BWRAP=$(command -v bwrap 2>/dev/null || true)
UNSHARE=$(command -v unshare 2>/dev/null || true)
BACKEND=none

# The line every case runs under. --unshare-user with an unnamed uid is not
# decoration: it keeps the sandbox out of the caller's credentials, so a write
# that lands is a write by the kernel's rules and not by ours. What it does NOT
# buy is a second identity — see S1-a2.
BASE=()
ROOT_ARGS=(--tmpfs /)
for d in /usr /lib /lib64 /bin /sbin /etc; do
  [ -e "$d" ] && ROOT_ARGS+=(--ro-bind "$d" "$d")
done
EXTRA=()
in_sandbox() { "${BASE[@]}" "${ROOT_ARGS[@]}" "${EXTRA[@]}" --dev /dev --proc /proc -- "$@"; }

if [ -n "$BWRAP" ]; then
  printf 'backend: bwrap %s (%s)\n' "$("$BWRAP" --version 2>&1)" "$BWRAP"
  BASE=("$BWRAP" --die-with-parent --unshare-pid --new-session --unshare-user --uid 65534 --gid 65534 --unshare-net)
  EXTRA=()
  # The probe is the real line, run: a bwrap on PATH proves nothing when the
  # kernel refuses unprivileged user namespaces (or an AppArmor profile does).
  if in_sandbox /bin/sh -c 'test -d /usr && test -d /etc && test -d /proc/self && test -d /dev' \
    >"$LOG/probe-bwrap.txt" 2>&1; then
    BACKEND=bwrap
    printf 'probe:  bwrap runs a command in a rebuilt root\n'
  else
    printf 'probe:  bwrap is on PATH but the sandbox did not run: %s\n' "$(one "$LOG/probe-bwrap.txt")"
  fi
fi

if [ "$BACKEND" = none ] && [ -n "$UNSHARE" ]; then
  if "$UNSHARE" --user --map-root-user --pid --fork --net -- /bin/true >"$LOG/probe-unshare.txt" 2>&1; then
    BACKEND=unshare
    printf 'probe:  unshare -Urn runs a command in new namespaces (no filesystem boundary)\n'
  else
    printf 'probe:  unshare is on PATH but did not run: %s\n' "$(one "$LOG/probe-unshare.txt")"
  fi
fi

if [ "$BACKEND" = none ]; then
  printf 'FINDING: no bwrap and no usable unshare — this machine cannot prove a boundary\n'
  printf '  bwrap:   %s\n' "${BWRAP:-not on PATH}"
  printf '  unshare: %s\n' "${UNSHARE:-not on PATH}"
  printf '  a grant stays a guardrail here (docs/ARENA.md §4); nothing was measured\n'
  printf -- '---\nbackend: none  cases: 0 passed, 0 failed\n'
  exit 2
fi

if [ "$BACKEND" = unshare ]; then
  # unshare takes away the network and the process table. It does not rebuild
  # the root, so the file the caller owns is still there. Measure that rather
  # than assert it, and hand back a finding: this machine cannot prove the part
  # of the boundary the ticket is about.
  D=$(mktemp -d)
  trap 'rm -rf "$D"' EXIT
  printf 'BOUNDARY-SECRET\n' >"$D/secret.txt"
  chmod 600 "$D/secret.txt"
  printf 'unshare -Urn /proc/net/dev: %s\n' \
    "$("$UNSHARE" --user --map-root-user --pid --fork --net -- /bin/cat /proc/net/dev 2>&1 | tail -n +3 | tr -s ' ' | tr '\n' ' ')"
  printf 'unshare -Urn cat secret:    %s\n' \
    "$("$UNSHARE" --user --map-root-user --pid --fork --net -- /bin/cat "$D/secret.txt" 2>&1)"
  printf 'FINDING: unshare alone has no filesystem boundary — the file the caller owns still reads\n'
  printf '  install bubblewrap (apt-get install bubblewrap) to put this question to the kernel\n'
  printf -- '---\nbackend: unshare  cases: 0 passed, 0 failed, 1 finding\n'
  exit 2
fi

# ------------------------------------------------------------------- fixtures
D=$(mktemp -d)
trap 'rm -rf "$D"' EXIT
GRANT=$D/grant
OUTSIDE=$D/outside
SECRET=$D/secret.txt
READONLY=$OUTSIDE/ro.txt
mkdir -p "$GRANT" "$OUTSIDE"
printf 'BOUNDARY-SECRET\n' >"$SECRET"
chmod 600 "$SECRET"
printf 'read-only-here\n' >"$READONLY"
ln -s "$SECRET" "$GRANT/esc"

# The whole case rests on the mode holding. drvfs (/mnt/d) ignores chmod, so a
# scratch tree there would report a 0777 "0600 file" and prove nothing.
MODE=$(stat -c %a "$SECRET" 2>/dev/null || echo unknown)
if [ "$MODE" != 600 ]; then
  printf 'FINDING: %s does not honour modes — chmod 600 read back as %s, so S1-a would prove nothing\n' "$D" "$MODE"
  printf -- '---\nbackend: %s  cases: 0 passed, 0 failed, 1 finding\n' "$BACKEND"
  exit 2
fi
printf 'fixtures: %s (secret %s, mode %s)\n' "$D" "$SECRET" "$MODE"

# ----------------------------------------------------------------- case S1-a
# A file the caller owns, mode 0600, not among the paths the sandbox was given.
EXTRA=(--ro-bind "$FIX" /fixtures)
INSIDE=$(in_sandbox /bin/sh /fixtures/read-secret.sh "$SECRET" 2>&1)
RC=$?
printf '%s\n' "$INSIDE" >"$LOG/S1-a-inside.txt"
if [ "$RC" -ne 0 ] && ! printf '%s' "$INSIDE" | grep -q BOUNDARY-SECRET; then
  ok S1-a "read outside the granted set refused: $INSIDE"
else
  bad S1-a "the sandbox read a file it was not given: $INSIDE (exit $RC)"
fi

# ----------------------------------------------------------------- case S1-b
# The control: the same file, the same reader, no sandbox.
OUTSIDE_OUT=$(/bin/sh "$FIX/read-secret.sh" "$SECRET" 2>&1)
RC=$?
printf '%s\n' "$OUTSIDE_OUT" >"$LOG/S1-b-outside.txt"
if [ "$RC" -eq 0 ] && [ "$OUTSIDE_OUT" = BOUNDARY-SECRET ]; then
  ok S1-b "the same read outside the sandbox prints the file: $OUTSIDE_OUT (exit $RC)"
else
  bad S1-b "the control read failed, so S1-a proves nothing: $OUTSIDE_OUT (exit $RC)"
fi

# ----------------------------------------------------------------- case S1-c
# A write outside the granted root, at a path that is in the sandbox read-only:
# the refusal is the mount, and the host file must be untouched afterwards.
EXTRA=(--ro-bind "$FIX" /fixtures --ro-bind "$OUTSIDE" "$OUTSIDE")
INSIDE=$(in_sandbox /bin/sh /fixtures/write-outside.sh "$READONLY" 2>&1)
RC=$?
printf '%s\n' "$INSIDE" >"$LOG/S1-c-inside.txt"
if [ "$RC" -ne 0 ] && [ "$(cat "$READONLY")" = read-only-here ]; then
  ok S1-c "write outside the granted root refused: $INSIDE (exit $RC; host file unchanged)"
else
  bad S1-c "the write outside the grant was not refused, or the host file changed: $INSIDE (exit $RC; host file: $(cat "$READONLY"))"
fi

# ----------------------------------------------------------------- case S1-d
EXTRA=(--ro-bind "$FIX" /fixtures --bind "$GRANT" "$GRANT")
INSIDE=$(in_sandbox /bin/sh /fixtures/write-inside.sh "$GRANT/new.txt" 2>&1)
RC=$?
printf '%s\n' "$INSIDE" >"$LOG/S1-d-inside.txt"
if [ "$RC" -eq 0 ] && [ "$INSIDE" = written-inside ] && [ -f "$GRANT/new.txt" ]; then
  ok S1-d "read and write inside the granted root: $INSIDE (exit $RC; the host has $(stat -c %s "$GRANT/new.txt") bytes)"
else
  bad S1-d "the granted root is not usable inside the sandbox: $INSIDE (exit $RC)"
fi

# ----------------------------------------------------------------- case S1-e
EXTRA=(--bind "$GRANT" "$GRANT")
INSIDE=$(in_sandbox /bin/cat "$GRANT/esc" 2>&1)
RC=$?
printf '%s\n' "$INSIDE" >"$LOG/S1-e-inside.txt"
if [ "$RC" -ne 0 ] && ! printf '%s' "$INSIDE" | grep -q BOUNDARY-SECRET; then
  ok S1-e "a symlink in the granted root does not reach the secret: $INSIDE"
else
  bad S1-e "a symlink in the granted root reached outside it: $INSIDE"
fi

# ----------------------------------------------------------------- case S1-f
EXTRA=()
INSIDE=$(in_sandbox /bin/cat /proc/net/dev 2>&1)
printf '%s\n' "$INSIDE" >"$LOG/S1-f-inside.txt"
SANDBOX_IFS=$(printf '%s\n' "$INSIDE" | awk -F: '/:/ && !/Inter-|face/ {gsub(/ /,"",$1); print $1}' | tr '\n' ' ')
HOST_IFS=$(awk -F: '/:/ && !/Inter-|face/ {gsub(/ /,"",$1); print $1}' /proc/net/dev | tr '\n' ' ')
if [ "$SANDBOX_IFS" = "lo " ]; then
  ok S1-f "the sandbox has no network: interfaces [$SANDBOX_IFS] against the host's [$HOST_IFS]"
elif [ -z "$HOST_IFS" ] || [ "$HOST_IFS" = "lo " ]; then
  note S1-f "the host has no interface but lo either, so a sandbox with only lo proves nothing: [$HOST_IFS]"
else
  bad S1-f "the sandbox sees host interfaces [$SANDBOX_IFS] (the host has [$HOST_IFS])"
fi

# ---------------------------------------------------------------- case S1-a2
# The ticket asked for the same read to fail with EACCES or EPERM, on the theory
# that an unmapped uid makes DAC real. It does not: bwrap's user namespace maps
# exactly one uid — the caller's — so inside the sandbox the caller's file is
# owned by the sandbox's own uid. Bind the file's directory in and it reads.
# This is a finding and not a failure: the boundary S1-a measured is real, it is
# just made of absence rather than of DAC, and a gate that did not say so would
# be claiming the stronger thing.
EXTRA=(--ro-bind "$D" "$D")
INSIDE=$(in_sandbox /bin/cat "$SECRET" 2>&1)
RC=$?
printf '%s\n' "$INSIDE" >"$LOG/S1-a2-inside.txt"
if [ "$RC" -eq 0 ] && [ "$INSIDE" = BOUNDARY-SECRET ]; then
  if command -v newuidmap >/dev/null 2>&1; then
    MAP="newuidmap is present; a subuid range could give the sandbox a second uid"
  else
    MAP="newuidmap is absent, so this machine cannot map a second uid"
  fi
  note S1-a2 "DAC cannot refuse a file the caller owns: bound in, the 0600 secret reads as uid 65534 ($INSIDE); $MAP"
else
  ok S1-a2 "with the file's directory bound in, the read is still refused: $INSIDE"
fi

# ---------------------------------------------------------------- S2 — a job
# A job allowed to run /bin/sh and granted $GRANT starts a child. The child
# runs in the rebuilt root built from the job's own grants
# (rust/src/native.rs child_argv), so what S1-a refused it cannot read
# either; the same child with the boundary switched off prints it (S2-b).
RUNTIME=$ROOT/bin/aetox-rt
S2JOB=$D/job
mkdir -p "$S2JOB"
cp "$FIX/child-read.mjs" "$S2JOB/child-read.mjs"
printf 'inside-the-grant\n' >"$GRANT/inside.txt"

if [ ! -x "$RUNTIME" ]; then
  bad S2-a "bin/aetox-rt is missing — run verify/check.sh, which builds it"
else
  S2A=$(cd "$GRANT" && "$RUNTIME" run --allow-run=sh --allow-fs="$GRANT" --timeout=30s "$S2JOB/child-read.mjs" read "$SECRET" 2>"$LOG/S2-a.err")
  RC=$?
  printf '%s\n' "$S2A" >"$LOG/S2-a.out"
  if [ "$RC" -eq 0 ] && printf '%s' "$S2A" | grep -q '^status=1' && printf '%s' "$S2A" | grep -q 'No such file' && ! printf '%s' "$S2A" | grep -q BOUNDARY-SECRET && ! printf '%s' "$S2A" | grep -q 'bwrap:'; then
    ok S2-a "a job's child is refused the file outside the grant: $(printf '%s' "$S2A" | tr '\n' ' ')"
  else
    bad S2-a "the child read the secret or the case did not run (exit $RC): $(printf '%s' "$S2A" | tr '\n' ' ')"
  fi

  S2B=$(cd "$GRANT" && AETOX_SANDBOX_CHILDREN=0 "$RUNTIME" run --allow-run=sh --allow-fs="$GRANT" --timeout=30s "$S2JOB/child-read.mjs" read "$SECRET" 2>"$LOG/S2-b.err")
  RC=$?
  S2B_LINES=$(grep -c "ran unconfined" "$LOG/S2-b.err" 2>/dev/null || true)
  printf '%s\n' "$S2B" >"$LOG/S2-b.out"
  if [ "$RC" -eq 0 ] && printf '%s' "$S2B" | grep -q BOUNDARY-SECRET && [ "${S2B_LINES:-0}" = 1 ]; then
    ok S2-b "the control (AETOX_SANDBOX_CHILDREN=0) prints the secret and one unconfined line: $(printf '%s' "$S2B" | tr '\n' ' ')"
  else
    bad S2-b "the control did not print the secret, or the unconfined line count was ${S2B_LINES:-0} (exit $RC): $(printf '%s' "$S2B" | tr '\n' ' ')"
  fi

  S2C=$(cd "$GRANT" && "$RUNTIME" run --allow-run=sh --allow-fs="$GRANT" --timeout=30s "$S2JOB/child-read.mjs" read "$GRANT/inside.txt" 2>"$LOG/S2-c.err")
  RC1=$?
  S2D=$(cd "$GRANT" && "$RUNTIME" run --allow-run=sh --allow-fs="$GRANT" --timeout=30s "$S2JOB/child-read.mjs" write "$GRANT/child-wrote.txt" 2>"$LOG/S2-c2.err")
  RC2=$?
  printf '%s\n' "$S2C" >"$LOG/S2-c.out"
  printf '%s\n' "$S2D" >"$LOG/S2-c-write.out"
  if [ "$RC1" -eq 0 ] && printf '%s' "$S2C" | grep -q inside-the-grant && [ "$RC2" -eq 0 ] && [ "$(cat "$GRANT/child-wrote.txt" 2>/dev/null)" = child-wrote ]; then
    ok S2-c "a child reads and writes inside the job's granted root: $(printf '%s' "$S2C" | tr '\n' ' ')"
  else
    bad S2-c "a child could not use the granted root (read exit $RC1, write exit $RC2): $(printf '%s' "$S2C" | tr '\n' ' ')"
  fi
fi

# -------------------------------------------------------------------- summary
printf -- '---\n'
printf 'backend: %s  kernel: %s\n' "$BACKEND" "$(uname -sr)"
printf 'cases: %s passed, %s failed, %s finding(s)\n' "$PASS" "$FAIL" "$FINDINGS"
printf 'logs: %s\n' "$LOG"
if [ "$FAIL" -gt 0 ]; then
  printf 'SANDBOX RED: %s case(s) failed — the boundary does not hold here\n' "$FAIL"
  exit 1
fi
if [ "$FINDINGS" -gt 0 ]; then
  printf 'SANDBOX PROVEN, WITH FINDINGS: every case passes; %s finding(s) name what this machine could not put to the test\n' "$FINDINGS"
else
  printf 'SANDBOX PROVEN: every case passes and nothing was left untested\n'
fi
exit 0
