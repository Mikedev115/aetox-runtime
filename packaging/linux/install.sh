#!/usr/bin/env bash
# Puts aetox-rt on PATH and registers the desktop entry and its icons.
#
# Linux keeps no icon inside an executable: the kernel runs an ELF, and the
# desktop environment looks the picture up by name from the entry installed
# here. Until this runs, the archive is a binary and its esbuild sidecar with no
# icon anywhere.
#
#   ./install.sh                    # into ~/.local
#   PREFIX=/usr/local sudo -E ./install.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
bindir="$prefix/bin"
share="$prefix/share"

mkdir -p "$bindir" "$share/applications" "$share/icons"
install -m 0755 "$here/aetox-rt" "$bindir/aetox-rt"
install -m 0755 "$here/esbuild" "$bindir/esbuild"
install -m 0644 "$here/share/applications/aetox-runtime.desktop" "$share/applications/"
cp -R "$here/share/icons/hicolor" "$share/icons/"

# Both are caches the desktop rebuilds on its own schedule; a machine without the
# tool is not a failed install.
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$share/icons/hicolor" >/dev/null 2>&1 || true
fi

printf 'aetox-rt installed into %s\n' "$bindir" >&2
case ":${PATH:-}:" in
  *":$bindir:"*) ;;
  *) printf 'add %s to PATH to call it as aetox-rt\n' "$bindir" >&2 ;;
esac
