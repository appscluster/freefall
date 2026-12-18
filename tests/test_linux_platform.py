"""Linux platform fallthrough unit tests: no Quartz imports on Linux."""

from __future__ import annotations

from contextlib import nullcontext
from types import SimpleNamespace

import pytest

from freefall import platforms
from freefall.act import backend as act_backend
from freefall.act.interrupt import UserInputMonitor
from freefall.capture import backends as capture_backends
from freefall.capture import displays as capture_displays
from freefall.safety.killswitch import KillSwitch


def test_local_platform_recognizes_linux(monkeypatch):
    monkeypatch.setattr(platforms, "sys", SimpleNamespace(platform="linux"))
    assert platforms.local_platform() == "linux"
    monkeypatch.setattr(platforms, "sys", SimpleNamespace(platform="linux2"))
    assert platforms.local_platform() == "linux"
    monkeypatch.setattr(platforms, "sys", SimpleNamespace(platform="win32"))
    assert platforms.local_platform() == "windows"
    monkeypatch.setattr(platforms, "sys", SimpleNamespace(platform="darwin"))
    assert platforms.local_platform() == "macos"


def test_linux_displays_enumerate_via_mss(monkeypatch):
    import mss

    monkeypatch.setattr(capture_displays, "sys", SimpleNamespace(platform="linux"))
    fake_monitors = [
        {"left": 0, "top": 0, "width": 3840, "height": 1080},
        {"left": 0, "top": 0, "width": 1920, "height": 1080},
        {"left": 1920, "top": 0, "width": 1920, "height": 1080},
    ]
    monkeypatch.setattr(mss, "mss", lambda: nullcontext(SimpleNamespace(monitors=fake_monitors)))
    found = capture_displays.list_displays()
    assert len(found) == 2
    assert found[0].display_id == 1 and found[0].is_main and found[0].width_pt == 1920.0
    assert found[1].display_id == 2 and not found[1].is_main and found[1].x == 1920.0
    assert capture_displays.cursor_position() == (0.0, 0.0)


def test_linux_capture_backend_uses_mss_and_rejects_sck(monkeypatch):
    monkeypatch.setattr(capture_backends, "sys", SimpleNamespace(platform="linux"))
    assert isinstance(capture_backends.make_backend("auto"), capture_backends.MSSBackend)
    assert isinstance(capture_backends.make_backend("mss"), capture_backends.MSSBackend)
    with pytest.raises(capture_backends.CaptureError, match="macOS-only"):
        capture_backends.make_backend("sck")
    with pytest.raises(capture_backends.CaptureError, match="exclude-app"):
        capture_backends.make_backend("auto", ["org.example.Secret"])


def test_linux_live_input_and_interrupt_avoid_quartz(monkeypatch):
    monkeypatch.setattr(act_backend, "sys", SimpleNamespace(platform="linux"))
    with pytest.raises(RuntimeError, match="freefall-linux"):
        act_backend.live_backend()

    from freefall.act import interrupt

    monkeypatch.setattr(interrupt, "sys", SimpleNamespace(platform="linux"))
    mon = UserInputMonitor(KillSwitch()).start()
    assert mon.error is not None
    assert "freefall-linux" in mon.error
    assert "Quartz" not in mon.error
