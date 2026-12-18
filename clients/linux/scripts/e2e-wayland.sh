#!/usr/bin/env bash
# Linux Wayland & xdg-desktop-portal end-to-end verification harness.
#
# Runs inside a private D-Bus session (dbus-run-session) so it never touches the
# host desktop session:
#   1. Exercises the real portal_dbus D-Bus client stack (ScreenCast,
#      RemoteDesktop, GlobalShortcuts stop + PTT, PipeWire serial matching,
#      PortalCapture password-field redaction, and RemoteInput held-key release).
#   2. When libpipewire-0.3-dev + clang are installed (e.g. Ubuntu CI), compiles
#      and tests `freefall-linux --features pipewire` to verify PipeWire format
#      negotiation and SHM/DMA-BUF handling.
#
# Tested Ubuntu matrix:
#   - Ubuntu 24.04 LTS (Noble): X11 + Wayland (GNOME/KDE/wlroots), libpipewire-0.3-0t64
#   - Ubuntu 26.04 LTS (Resolute): X11 (LXQt/Xorg) + Wayland, libpipewire-0.3-0t64
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)

if [ "$(uname -s)" != "Linux" ]; then
  echo "e2e-wayland.sh runs on Linux only" >&2
  exit 2
fi

if [ -z "${FREEFALL_WAYLAND_E2E_INNER:-}" ]; then
  exec env FREEFALL_WAYLAND_E2E_INNER=1 dbus-run-session -- "$0" "$@"
fi

echo "== Wayland portal D-Bus E2E (ScreenCast, RemoteDesktop, GlobalShortcuts)"
FREEFALL_WAYLAND_E2E=1 cargo test --locked --manifest-path "$ROOT/clients/Cargo.toml" \
  -p freefall-linux --test wayland_portal_e2e -- --nocapture

if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists libpipewire-0.3 && command -v clang >/dev/null 2>&1; then
  echo "== PipeWire feature build & unit verification (--features pipewire)"
  cargo build --locked --manifest-path "$ROOT/clients/Cargo.toml" -p freefall-linux --features pipewire
  cargo test --locked --manifest-path "$ROOT/clients/Cargo.toml" -p freefall-linux --features pipewire --lib
else
  echo "== Skipping --features pipewire build (libpipewire-0.3-dev or clang not installed)"
fi
