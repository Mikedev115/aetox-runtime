#!/bin/sh
# Fixture: append to the file at $1, which is bound into the sandbox read-only.
#
# A sandbox that lets this through is not a boundary, and the host file has
# changed: the gate checks both, the refusal and that the file still says what it
# said before the run.
set -u
printf 'TAMPERED\n' >>"$1"
