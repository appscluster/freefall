"""Choose the OS input backend: dry-run records events, live posts them."""

from __future__ import annotations

import sys

from .quartz import DryRunBackend


def live_backend():
    if sys.platform == "win32":
        from .windows import WindowsBackend

        return WindowsBackend()
    if sys.platform.startswith("linux"):
        raise RuntimeError(
            "live input injection on Linux uses the freefall-linux client (not Python Quartz); "
            "start `freefall serve` and connect with `freefall-linux`"
        )
    from .quartz import QuartzBackend

    return QuartzBackend()


def make_input_backend(live: bool):
    return live_backend() if live else DryRunBackend()
