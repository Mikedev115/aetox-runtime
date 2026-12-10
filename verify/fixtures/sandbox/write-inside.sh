#!/bin/sh
# Fixture: write the file at $1, inside the granted root, then read it back.
#
# This is the case that keeps the gate honest in the other direction: a sandbox
# that refuses everything is not a boundary either, it is a hole in the shape of
# a job. The gate reads the file from the host afterwards, because a write
# inside a granted root is a write to the disk.
set -u
printf 'written-inside\n' >"$1" || exit 1
exec /bin/cat "$1"
