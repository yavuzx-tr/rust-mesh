#!/usr/bin/env bash
# One-line RustMesh installer for Linux (no root):
#   curl -fsSL https://raw.githubusercontent.com/yavuzx-tr/rust-mesh/main/install.sh | bash
# Downloads the latest release, verifies its SHA-256 and installs into ~/.local.
set -euo pipefail

REPO="yavuzx-tr/rust-mesh"
ARCH="$(uname -m)"
NAME="rustmesh-linux-${ARCH}"
BASE="https://github.com/${REPO}/releases/latest/download"

say() { printf '\033[38;2;217;119;87m==>\033[0m %s\n' "$*"; }

if [ "$(uname -s)" != "Linux" ]; then
  echo "This installer is for Linux. On Windows run in PowerShell:" >&2
  echo "  irm https://raw.githubusercontent.com/${REPO}/main/install.ps1 | iex" >&2
  exit 1
fi
if [ "$ARCH" != "x86_64" ]; then
  echo "Only x86_64 builds are published for now (this machine is ${ARCH})." >&2
  exit 1
fi
command -v curl >/dev/null || { echo "curl is required" >&2; exit 1; }

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

say "Downloading the latest RustMesh release"
if ! curl -fL --progress-bar -o "$TMP/${NAME}.tar.gz" "${BASE}/${NAME}.tar.gz"; then
  echo >&2
  echo "No release is published yet (or the download failed)." >&2
  echo "Check https://github.com/${REPO}/releases and try again in a few minutes." >&2
  echo "Henüz yayınlanmış bir sürüm yok (ya da indirme başarısız oldu). Birkaç dakika sonra tekrar dene." >&2
  exit 1
fi
if curl -fsSL -o "$TMP/${NAME}.tar.gz.sha256" "${BASE}/${NAME}.tar.gz.sha256"; then
  say "Verifying checksum"
  (cd "$TMP" && sha256sum -c "${NAME}.tar.gz.sha256" >/dev/null) || { echo "Checksum mismatch — aborting." >&2; exit 1; }
fi

tar xzf "$TMP/${NAME}.tar.gz" -C "$TMP"
say "Installing into ~/.local"
"$TMP/${NAME}/install.sh"

say "Done. Start RustMesh from your application menu or run: rustmesh"
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "Note: add ~/.local/bin to your PATH to run 'rustmesh' from a terminal." ;;
esac
