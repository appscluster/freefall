#!/usr/bin/env bash
# Build an Ubuntu/Debian .deb package installing freefall-linux,
# freefall-linux-app, the Freedesktop .desktop entry, SVG icon, and optional
# systemd --user unit. Builds locally; never uploads or publishes.
#
#   clients/linux/packaging/build-deb.sh [--no-pipewire]
#
# Output: .scratch/deb/freefall_<version>_<arch>.deb
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
OUT="$ROOT/.scratch/deb"
VERSION=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/clients/Cargo.toml" | head -1)
VERSION=${VERSION:-0.3.0}

if [ "$(uname -s)" != "Linux" ]; then
  echo "build-deb.sh runs on Linux only" >&2
  exit 2
fi

ARCH=$(dpkg --print-architecture 2>/dev/null || uname -m)
FEATURES=""
if [ "${1:-}" != "--no-pipewire" ] && command -v pkg-config >/dev/null 2>&1 && pkg-config --exists libpipewire-0.3 && command -v clang >/dev/null 2>&1; then
  FEATURES="--features pipewire"
fi

echo "1/4 build freefall-linux${FEATURES:+ ($FEATURES)} and freefall-linux-app (release)"
CARGO_HOME_DIR=${CARGO_HOME:-$HOME/.cargo}
export RUSTFLAGS="--remap-path-prefix=$HOME=/build-home --remap-path-prefix=$CARGO_HOME_DIR=/cargo --remap-path-prefix=$ROOT=/freefall"
export CARGO_TARGET_DIR="$OUT/target"
# shellcheck disable=SC2086
cargo build --locked --release --manifest-path "$ROOT/clients/Cargo.toml" -p freefall-linux $FEATURES
cargo build --locked --release --manifest-path "$ROOT/clients/Cargo.toml" -p freefall-linux-app

echo "2/4 stage Debian package root"
STAGE="$OUT/freefall_${VERSION}_${ARCH}"
rm -rf "$STAGE"
mkdir -p \
  "$STAGE/DEBIAN" \
  "$STAGE/usr/bin" \
  "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/icons/hicolor/scalable/apps" \
  "$STAGE/usr/lib/systemd/user"

install -m 0755 "$CARGO_TARGET_DIR/release/freefall-linux" "$STAGE/usr/bin/freefall-linux"
install -m 0755 "$CARGO_TARGET_DIR/release/freefall-linux-app" "$STAGE/usr/bin/freefall-linux-app"
install -m 0644 "$ROOT/clients/linux/packaging/freefall.svg" "$STAGE/usr/share/icons/hicolor/scalable/apps/freefall.svg"
install -m 0644 "$ROOT/clients/linux/packaging/freefall-brain.service" "$STAGE/usr/lib/systemd/user/freefall-brain.service"

cat >"$STAGE/usr/share/applications/ai.freefall.app.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Freefall
Comment=Freefall local desktop agent (tray, Quick-Ask, Guide mode)
Exec=/usr/bin/freefall-linux-app
Icon=freefall
Terminal=false
Categories=Utility;Accessibility;
StartupNotify=false
EOF
chmod 0644 "$STAGE/usr/share/applications/ai.freefall.app.desktop"

INSTALLED_KB=$(du -sk "$STAGE/usr" | awk '{print $1}')
cat >"$STAGE/DEBIAN/control" <<EOF
Package: freefall
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_KB}
Maintainer: Freefall Contributors <noreply@freefall.ai>
Depends: libc6, at-spi2-core, python3 (>= 3.11), libpipewire-0.3-0t64 | libpipewire-0.3-0
Recommends: pipewire-bin | pulseaudio-utils | alsa-utils, gnome-keyring | kwalletmanager, xdg-utils
Description: Freefall native Linux desktop client and CLI
 Native Linux client (freefall-linux-app tray/Quick-Ask/Guide overlay and
 freefall-linux headless CLI) for the Freefall desktop agent on X11 and
 Wayland.
EOF
chmod 0644 "$STAGE/DEBIAN/control"

echo "3/4 check for build machine path leaks"
LEAKS=$(grep -rlF --binary-files=text -e "$HOME" -e "$ROOT" "$STAGE/usr" "$STAGE/DEBIAN" || true)
if [ -n "$LEAKS" ]; then
  echo "build machine paths found in:" >&2
  echo "$LEAKS" >&2
  exit 1
fi
echo "clean: no $HOME or $ROOT in package payload"

echo "4/4 build .deb"
DEB="$OUT/freefall_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$STAGE" "$DEB"
dpkg-deb --info "$DEB"
dpkg-deb --contents "$DEB"
if command -v lintian >/dev/null 2>&1; then
  lintian "$DEB" || true
fi
sha256sum "$DEB"
echo "built $DEB (not published)"
