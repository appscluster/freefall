"""Linux desktop environment checks for `freefall doctor`."""

from __future__ import annotations

import ctypes
import os
import shutil
from collections.abc import Callable, Mapping
from pathlib import Path

ATSPI_LAUNCHERS = (
    "/usr/libexec/at-spi-bus-launcher",
    "/usr/lib/at-spi2-core/at-spi-bus-launcher",
    "/usr/lib/at-spi-bus-launcher",
)


def detect_display_server(env: Mapping[str, str] | None = None) -> str:
    """Return 'wayland', 'x11', or 'none' (matches clients/linux/src/display.rs)."""
    e = os.environ if env is None else env
    kind = (e.get("XDG_SESSION_TYPE") or "").strip().lower()
    if kind == "wayland" or bool(e.get("WAYLAND_DISPLAY")):
        return "wayland"
    if kind == "x11" or bool(e.get("DISPLAY")):
        return "x11"
    return "none"


def has_libpipewire() -> bool:
    try:
        ctypes.CDLL("libpipewire-0.3.so.0")
        return True
    except OSError:
        return False


def has_atspi(
    launcher_paths: tuple[str, ...] = ATSPI_LAUNCHERS,
    is_executable: Callable[[str], bool] | None = None,
) -> bool:
    check = is_executable or (lambda p: os.path.isfile(p) and os.access(p, os.X_OK))
    if any(check(p) for p in launcher_paths):
        return True
    try:
        ctypes.CDLL("libatspi.so.0")
        return True
    except OSError:
        return False


def find_linux_client(repo_root: Path | None = None) -> str | None:
    """Find `freefall-linux` on PATH or inside a source checkout's target dir."""
    found = shutil.which("freefall-linux")
    if found:
        return found
    root = repo_root or Path(__file__).resolve().parents[2]
    for profile in ("release", "debug"):
        candidate = root / "clients" / "target" / profile / "freefall-linux"
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    return None


def checks(
    *,
    env: Mapping[str, str] | None = None,
    pipewire_ok: bool | None = None,
    atspi_ok: bool | None = None,
    client_path: str | None = None,
    check_client: bool = True,
    mic_row: tuple[str, str, str] | None = None,
) -> list[tuple[str, str, str]]:
    """Return (name, status, detail) rows for `freefall doctor` on Linux."""
    e = os.environ if env is None else env
    server = detect_display_server(e)
    rows: list[tuple[str, str, str]] = []

    if server == "wayland":
        disp = e.get("WAYLAND_DISPLAY") or "session"
        rows.append(("Display server", "ok (Wayland)", f"WAYLAND_DISPLAY={disp} (ScreenCast + RemoteDesktop portals)"))
    elif server == "x11":
        disp = e.get("DISPLAY") or "session"
        rows.append(("Display server", "ok (X11)", f"DISPLAY={disp} (root/Composite capture, XInput2 Esc x2)"))
    else:
        rows.append(("Display server", "MISSING", "DISPLAY and WAYLAND_DISPLAY are unset (no graphical session)"))

    atspi = has_atspi() if atspi_ok is None else atspi_ok
    if atspi:
        rows.append(("AT-SPI bus", "ok", "Private mode element reading and Background mode actions"))
    else:
        rows.append(("AT-SPI bus", "MISSING", "Private/Background mode needs at-spi2-core"))

    pw = has_libpipewire() if pipewire_ok is None else pipewire_ok
    if pw:
        rows.append(("PipeWire", "ok", "libpipewire-0.3.so.0 available for Wayland capture"))
    elif server == "wayland":
        rows.append(("PipeWire", "MISSING", "Wayland capture needs libpipewire-0.3.so.0"))
    else:
        rows.append(("PipeWire", "optional", "not needed on X11 (only required for Wayland capture)"))

    client = client_path if not check_client else (client_path or find_linux_client())
    if client:
        rows.append(("Linux client", "ok", client))
    else:
        rows.append(
            (
                "Linux client",
                "not built",
                "build with `cargo build --locked --release --manifest-path clients/Cargo.toml -p freefall-linux`",
            )
        )

    if mic_row is not None:
        rows.append(mic_row)
    return rows


def fixes(perms: list[tuple[str, str, str]]) -> list[str]:
    """Plain-word Linux remediation steps for any missing checks."""
    out: list[str] = []
    for name, status, _why in perms:
        if name == "Display server" and status == "MISSING":
            out.append(
                "No graphical session detected (DISPLAY and WAYLAND_DISPLAY are unset). "
                "Run Freefall from a desktop terminal, or pass `--fake` to `freefall-linux` for an offline test."
            )
        elif name == "AT-SPI bus" and status == "MISSING":
            out.append(
                "AT-SPI accessibility bus is missing (needed for Private and Background modes). "
                "Install it on Ubuntu/Debian with: sudo apt install at-spi2-core"
            )
        elif name == "PipeWire" and status == "MISSING":
            out.append(
                "Wayland screen capture requires libpipewire-0.3.so.0. "
                "Install it on Ubuntu/Debian with: sudo apt install libpipewire-0.3-0t64 (older releases: libpipewire-0.3-0)"
            )
        elif name == "Linux client" and status == "not built":
            out.append(
                "The Linux desktop client (`freefall-linux`) is not built or on PATH. "
                "Build it with: cargo build --locked --release --manifest-path clients/Cargo.toml -p freefall-linux"
            )
    return out
