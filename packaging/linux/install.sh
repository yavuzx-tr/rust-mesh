#!/usr/bin/env bash
# RustMesh user-space installer — no root required.
#
# Installs the binary to ~/.local/bin/rustmesh, hicolor PNG + SVG icons, a .desktop entry
# (application menu / app center, rustmesh:// invite links) and AppStream metadata, then
# refreshes the desktop, MIME and icon caches.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN=""
for candidate in \
  "$HERE/rustmesh" \
  "$HERE/rustmesh-linux-$(uname -m)/rustmesh" \
  "$HERE/../target/release/rustmesh"; do
  if [ -x "$candidate" ]; then BIN="$candidate"; break; fi
done
if [ -z "$BIN" ]; then
  echo "rustmesh binary not found next to install.sh — run ./scripts/build-linux.sh first." >&2
  exit 1
fi

# The binary carries its own icons and desktop entry, so installation logic lives in one place.
"$BIN" --install

DAEMON="$(dirname "$BIN")/rustmesh-daemon"
if [ -x "$DAEMON" ]; then
  install -m 0755 "$DAEMON" "$HOME/.local/bin/rustmesh-daemon"
  echo "  [ok] daemon   → $HOME/.local/bin/rustmesh-daemon"
fi
