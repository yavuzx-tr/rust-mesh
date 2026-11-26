#!/usr/bin/env bash
# Build the optimized RustMesh release binaries and package dist/rustmesh-linux-x86_64.tar.gz.
#
#   ./scripts/build-linux.sh            # build + package
#   ./scripts/build-linux.sh --install  # …and install into ~/.local for the current user
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
ARCH="$(uname -m)"
NAME="rustmesh-linux-${ARCH}"
DIST="$ROOT/dist"

say() { printf '\033[38;2;217;119;87m==>\033[0m %s\n' "$*"; }

# ---------------------------------------------------------------- toolchain
command -v cargo >/dev/null || { echo "Rust is required: https://rustup.rs" >&2; exit 1; }
say "$(rustc --version)"

# ---------------------------------------------------------------- ALSA + PipeWire headers (cpal, screen capture)
if ! pkg-config --exists alsa libpipewire-0.3 libspa-0.2 2>/dev/null; then
  if sudo -n true 2>/dev/null && command -v dnf >/dev/null; then
    say "Installing alsa-lib-devel and pipewire-devel with passwordless sudo"
    sudo -n dnf install -y alsa-lib-devel pipewire-devel
  elif sudo -n true 2>/dev/null && command -v apt-get >/dev/null; then
    say "Installing libasound2-dev and libpipewire-0.3-dev with passwordless sudo"
    sudo -n apt-get install -y libasound2-dev libpipewire-0.3-dev
  elif command -v dnf >/dev/null && command -v rpm2cpio >/dev/null; then
    SYSROOT="$HOME/.cache/rustmesh-build-sysroot"
    PC="$SYSROOT/usr/lib64/pkgconfig"
    if [ ! -f "$PC/alsa.pc" ] || [ ! -f "$PC/libpipewire-0.3.pc" ] || [ ! -f "$PC/libspa-0.2.pc" ]; then
      say "No sudo: extracting alsa-lib-devel + pipewire-devel into a user-space sysroot ($SYSROOT)"
      TMP="$(mktemp -d)"
      (cd "$TMP" && dnf download --arch "$ARCH" alsa-lib-devel pipewire-devel >/dev/null)
      mkdir -p "$SYSROOT"
      for rpm in "$TMP"/*.rpm; do (cd "$SYSROOT" && rpm2cpio "$rpm" | cpio -idmu 2>/dev/null); done
      ln -sf "$(ls /usr/lib64/libasound.so.2.* | head -1)" "$SYSROOT/usr/lib64/libasound.so"
      ln -sf /usr/lib64/libpipewire-0.3.so.0 "$SYSROOT/usr/lib64/libpipewire-0.3.so"
      for f in "$PC"/*.pc; do
        sed -i "s|^prefix=/usr|prefix=$SYSROOT/usr|; s|^libdir=/usr/lib64|libdir=$SYSROOT/usr/lib64|; s|^includedir=/usr/include|includedir=$SYSROOT/usr/include|" "$f"
      done
      rm -rf "$TMP"
    fi
    export PKG_CONFIG_PATH="$PC${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  else
    echo "ALSA/PipeWire development files are missing. Install alsa-lib-devel pipewire-devel (Fedora) or libasound2-dev libpipewire-0.3-dev (Debian/Ubuntu)." >&2
    exit 1
  fi
fi
# bindgen (libspa) needs clang's builtin headers when only libclang is installed.
if [ -z "${BINDGEN_EXTRA_CLANG_ARGS:-}" ]; then
  CLANG_INC="$( (ls -d /usr/lib/clang/*/include /usr/lib64/clang/*/include 2>/dev/null || true) | sort -V | tail -1)"
  [ -n "$CLANG_INC" ] && export BINDGEN_EXTRA_CLANG_ARGS="-I$CLANG_INC"
fi

# ---------------------------------------------------------------- build
say "Building release binaries (LTO=fat, codegen-units=1 — this takes a while)"
cargo build --release --locked -p app-ui -p headless-daemon

# ---------------------------------------------------------------- package
say "Packaging $NAME"
rm -rf "$DIST/$NAME"
mkdir -p "$DIST/$NAME"
cp target/release/rustmesh target/release/rustmesh-daemon "$DIST/$NAME/"
cp packaging/linux/install.sh "$DIST/$NAME/install.sh"
chmod +x "$DIST/$NAME/install.sh"
"$DIST/$NAME/rustmesh" --export-icons "$DIST/$NAME/icons" >/dev/null
cp README.md LICENSE-MIT LICENSE-APACHE "$DIST/$NAME/"
tar -C "$DIST" -czf "$DIST/$NAME.tar.gz" "$NAME"
# Convenience copies so `./dist/install.sh` works straight from the repository.
cp packaging/linux/install.sh "$DIST/install.sh"
chmod +x "$DIST/install.sh"
(cd "$DIST" && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")

say "Done:"
ls -lh "$DIST/$NAME.tar.gz" "$DIST/$NAME/rustmesh" "$DIST/$NAME/rustmesh-daemon"

if [ "${1:-}" = "--install" ]; then
  "$DIST/install.sh"
fi
