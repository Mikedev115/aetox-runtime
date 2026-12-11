#!/bin/sh
# Fixture: read the file at $1.
#
# Outside the sandbox it prints the secret, which is the control: the file
# exists, the caller owns it, and it is readable. Inside the sandbox it must
# fail, and it must print the kernel's own words when it does — the gate keeps
# that line, because "No such file or directory" and "Permission denied" are
# different claims, and neither one is a claim about this script.
set -u
exec /bin/cat "$1"
