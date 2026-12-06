#!/usr/bin/env bash
# F14 — the build path. Every fixture under fixtures/bundle/ is built with
# `aetox-rt build`, the dist it writes is checked for the page it names, and the
# page is opened in a real headless browser that must show the text the fixture
# is written to produce. A build that emits bytes nobody can render is not a
# pass.
#
#   bash verify/bundle.sh        # prints one summary line; exit 0 when green
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
AETOX="$ROOT/bin/aetox-rt"
TMP="$ROOT/.aetox-rt/tmp/verify/f14"
mkdir -p "$TMP"

EDGE="/mnt/c/Program Files (x86)/Microsoft/Edge/Application/msedge.exe"
[ -x "$EDGE" ] || EDGE="/mnt/c/Program Files/Google/Chrome/Application/chrome.exe"
if [ ! -x "$EDGE" ]; then
  echo "no headless browser at $EDGE"
  exit 1
fi

PIDS=""
cleanup() {
  for p in $PIDS; do kill "$p" 2>/dev/null; done
  wait 2>/dev/null
}
trap cleanup EXIT

# name | page | text the page must show
CASES="plain|index.html|plain 1
svelte|index.html|hello aetox 2
svelte|index.html|from parent
loaders|index.html|raw text | true | 7 | pong:ping
glob|index.html|2 | ./notes/a.md | note a | 2 | true | true
two|index.html|index page
two|office.html|office page
katex|index.html|katex fixture"

printf '%s\n' "$CASES" >"$TMP/cases.txt"

n=0
ok=0
bad=""
port=8801
while IFS='|' read -r name page want; do
  [ -z "$name" ] && continue
  dir="$TMP/$name-$page"
  rm -rf "$dir"
  mkdir -p "$dir"
  n=$((n + 1))
  if ! timeout 300 "$AETOX" build --store="$ROOT" --out="$dir/dist" "fixtures/bundle/$name" >"$dir/build.log" 2>&1; then
    bad="$bad $name(build)"
    printf '%s: build failed: %s\n' "$name" "$(tail -2 "$dir/build.log" | tr '\n' ' ')"
    continue
  fi
  if [ ! -f "$dir/dist/$page" ]; then
    bad="$bad $name($page)"
    printf '%s: no %s in dist\n' "$name" "$page"
    continue
  fi
  python3 -m http.server "$port" --bind 127.0.0.1 --directory "$dir/dist" >/dev/null 2>&1 </dev/null &
  PIDS="$PIDS $!"
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    python3 -c "import urllib.request,sys; sys.exit(0 if urllib.request.urlopen('http://127.0.0.1:$port/$page', timeout=1).status == 200 else 1)" 2>/dev/null </dev/null && break
    sleep 0.3
  done
  dom="$dir/dom.html"
  : >"$dom"
  # Edge is a Windows process: it cannot open a /mnt/... profile path.
  profile=$(wslpath -w "$dir/profile" 2>/dev/null || echo "$dir/profile")
  for _ in 1 2 3; do
    timeout 60 "$EDGE" --headless=new --disable-gpu --no-first-run \
      --user-data-dir="$profile" --virtual-time-budget=4000 \
      --dump-dom "http://127.0.0.1:$port/$page" >"$dom" 2>/dev/null </dev/null
    [ -s "$dom" ] && break
    sleep 1
  done
  if [ ! -s "$dom" ]; then
    bad="$bad $name(no-dom)"
    printf '%s: the browser returned no DOM for %s\n' "$name" "$page"
  elif grep -qF "$want" "$dom"; then
    ok=$((ok + 1))
  else
    bad="$bad $name(no-text)"
    printf '%s: %s did not show %q\n' "$name" "$page" "$want"
  fi
  port=$((port + 1))
done <"$TMP/cases.txt"

if [ "$n" -eq 0 ]; then
  echo "no fixture was run"
  exit 1
fi
if [ "$ok" -eq "$n" ]; then
  echo "build path: $ok/$n pages built and booted with their text (plain, svelte, loaders, glob, two x2, katex)"
  exit 0
fi
echo "build path: $ok/$n pages; failed:$bad"
exit 1
