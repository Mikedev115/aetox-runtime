#!/usr/bin/env bash
# The one HTTP server the api corpus needs (fixtures/api/fetch.ts).
#   bash verify/serve.sh start|stop|probe
# Root: fixtures/api/httproot on 127.0.0.1:8787. It only ever kills the PID it
# started itself (by number, never by name); if something else already serves
# the exact body we need, start reports "external" and stop leaves it alone.
set -u
cd "$(dirname "$0")/.."
PIDFILE=.aetox-rt/tmp/httproot.pid

probe() {
  python3 - <<'PY' 2>/dev/null
import sys, urllib.request
try:
    with urllib.request.urlopen('http://127.0.0.1:8787/hello.txt', timeout=1) as r:
        sys.exit(0 if r.read().startswith(b'hello from httproot') else 1)
except Exception:
    sys.exit(1)
PY
}

case "${1:-probe}" in
  start)
    if probe; then echo "server: up (external)"; exit 0; fi
    mkdir -p .aetox-rt/tmp
    python3 -m http.server 8787 --bind 127.0.0.1 --directory fixtures/api/httproot \
      >.aetox-rt/tmp/httproot.log 2>&1 &
    pid=$!
    echo "$pid" > "$PIDFILE"
    for _ in $(seq 1 100); do
      if probe; then echo "server: up (pid $pid)"; exit 0; fi
      sleep 0.1
    done
    echo "server: FAILED to start on 127.0.0.1:8787" >&2
    exit 1
    ;;
  stop)
    if [ -f "$PIDFILE" ]; then
      pid=$(cat "$PIDFILE")
      if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
        kill "$pid" 2>/dev/null
        wait "$pid" 2>/dev/null
        echo "server: stopped (pid $pid)"
      fi
      rm -f "$PIDFILE"
    else
      echo "server: nothing owned here"
    fi
    ;;
  probe)
    if probe; then echo "server: up"; else echo "server: down"; exit 1; fi
    ;;
  *)
    echo "usage: serve.sh start|stop|probe" >&2
    exit 2
    ;;
esac
