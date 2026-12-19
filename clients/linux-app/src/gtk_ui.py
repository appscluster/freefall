#!/usr/bin/env python3
"""Authentic Freefall desktop UI for Linux (GTK3 + Cairo).

Matches the macOS Freefall design language (Theme.swift, PopoverView.swift,
SettingsView.swift, HistoryView.swift, Overlay.swift):
- Canopy orange (#FF6233 / #FF7246) accent on warm dark (#1D1F26 / #15171C)
- Cairo-rendered DropMark logo
- 360 px Freefall popover: header + status dot + gear, sending strip,
  mic-inside-ask field, Ctrl+Space keycap hint, Live toggle, 4-mode segmented
  control, Answer card (Copy / Insert / Dismiss), Now live step timeline with
  elapsed timer + capsule Stop pill, Recent tasks list, and History / Settings /
  Quit footer.
"""

from __future__ import annotations

import json
import math
import os
import sys
import threading
import time

import cairo
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk, Pango  # noqa: E402


# Exact Freefall Theme.swift palette (dark tokens)
CSS = b"""
window {
    background-color: #1D1F26;
    color: #F3F4F7;
}
.ff-popover-shell {
    background-color: #1D1F26;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 14px;
}
.ff-stop-dot {
    color: #FF5577;
}
.ff-popover {
    background-color: transparent;
}
.ff-headline {
    font-size: 13.5px;
    font-weight: 600;
    color: #F3F4F7;
}
.ff-title {
    font-size: 15px;
    font-weight: 600;
    color: #F3F4F7;
}
.ff-body {
    font-size: 12.5px;
    color: #F3F4F7;
}
.ff-label {
    font-size: 12px;
    font-weight: 600;
    color: #F3F4F7;
}
.ff-callout {
    font-size: 11.5px;
    color: #A4A9B5;
}
.ff-caption {
    font-size: 11px;
    font-weight: 500;
    color: #A4A9B5;
}
.ff-ink3 {
    font-size: 11px;
    color: #6D7380;
}
.ff-mono {
    font-family: monospace;
    font-size: 11px;
    color: #A4A9B5;
}
.ff-section-hdr {
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.6px;
    color: #6D7380;
}
.ff-hairline {
    background-color: rgba(255, 255, 255, 0.09);
    min-height: 1px;
}

/* Header gear icon button */
.ff-icon-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 6px;
    color: #A4A9B5;
    padding: 3px 6px;
    min-width: 24px;
    min-height: 24px;
    box-shadow: none;
}
.ff-icon-btn:hover {
    background-color: rgba(255, 255, 255, 0.07);
    color: #F3F4F7;
}

/* Ask field container (42px rounded sunken surface, subtle hairline border like macOS) */
.ff-ask-box {
    background-color: #15171C;
    border: 1px solid rgba(255, 255, 255, 0.11);
    border-radius: 10px;
    padding: 5px 8px 5px 6px;
    min-height: 34px;
}
.ff-ask-box-focused {
    border: 1px solid rgba(255, 255, 255, 0.24);
}
.ff-ask-entry {
    background-color: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    color: #F3F4F7;
    caret-color: #FF7246;
    font-size: 13px;
    padding: 0 4px;
    min-height: 28px;
}
.ff-ask-entry:focus {
    border: none;
    box-shadow: none;
}

/* Circular Canopy mic button inside Ask box */
.ff-mic-btn {
    background-color: transparent;
    background-image: none;
    border: 1.5px solid #FF7246;
    border-radius: 999px;
    color: #FF7246;
    min-width: 28px;
    min-height: 28px;
    padding: 0;
    box-shadow: none;
}
.ff-mic-btn:hover {
    background-color: rgba(255, 114, 70, 0.16);
}
.ff-mic-btn-listening {
    background-color: #FF6233;
    background-image: none;
    border: 1.5px solid #FF8F61;
    border-radius: 999px;
    color: #FFFFFF;
    min-width: 28px;
    min-height: 28px;
    padding: 0;
    box-shadow: none;
}
.ff-mic-btn-listening:hover {
    background-color: #FF7246;
}
.ff-mic-btn:disabled, .ff-mic-btn:disabled label {
    border-color: rgba(255, 114, 70, 0.35);
    color: rgba(255, 114, 70, 0.45);
    opacity: 1.0;
}

/* Keycap pill inside right side of Ask box */
.ff-keycap {
    background-color: #1D1F26;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
    padding: 2px 7px;
    font-family: monospace;
    font-size: 10.5px;
    font-weight: 500;
    color: #A4A9B5;
}

/* Segmented Mode control (subtle elevated charcoal active pill matching macOS) */
.ff-seg-tray {
    background-color: #15171C;
    border: 1px solid rgba(255, 255, 255, 0.07);
    border-radius: 9px;
    padding: 3px;
}
.ff-seg-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 7px;
    color: #8C919C;
    padding: 5px 6px;
    font-size: 12px;
    font-weight: 500;
    box-shadow: none;
    min-height: 24px;
}
.ff-seg-btn:hover {
    color: #D4D7DF;
    background-color: rgba(255, 255, 255, 0.04);
}
.ff-seg-btn:checked {
    background-color: #262934;
    color: #F3F4F7;
    font-weight: 600;
}
.ff-seg-btn:disabled, .ff-seg-btn:disabled label {
    color: #6D7380;
    opacity: 1.0;
}
.ff-seg-btn:checked:disabled, .ff-seg-btn:checked:disabled label {
    background-color: #232630;
    color: #E2E5EC;
    opacity: 1.0;
}

/* Sunken card (Answer card, Now timeline card, Confirm card) */
.ff-card {
    background-color: #15171C;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 10px;
    padding: 10px;
}
.ff-card-warn {
    background-color: #15171C;
    border: 1px solid rgba(255, 187, 46, 0.55);
    border-radius: 10px;
    padding: 10px;
}
.ff-card-error {
    background-color: #15171C;
    border: 1px solid rgba(255, 85, 119, 0.55);
    border-radius: 10px;
    padding: 10px;
}

/* Buttons matching macOS PrimaryButton, SecondaryButton, LinkButton, Stop capsule */
.ff-primary-btn {
    background-color: #FF6233;
    background-image: none;
    border: 1px solid #FF7246;
    border-radius: 7px;
    color: #FFFFFF;
    padding: 5px 12px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
}
.ff-primary-btn:hover {
    background-color: #FF7246;
}
.ff-secondary-btn {
    background-color: #242730;
    background-image: none;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 7px;
    color: #F3F4F7;
    padding: 4px 10px;
    font-size: 11.5px;
    font-weight: 600;
    box-shadow: none;
}
.ff-secondary-btn:hover {
    background-color: #2E323E;
}
.ff-link-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    color: #A4A9B5;
    padding: 2px 4px;
    font-size: 11.5px;
    font-weight: 500;
    box-shadow: none;
}
.ff-link-btn:hover {
    color: #FF7246;
}
.ff-stop-capsule {
    background-color: #1D1F26;
    background-image: none;
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 999px;
    color: #F3F4F7;
    padding: 2px 9px;
    font-size: 11px;
    font-weight: 600;
    min-height: 22px;
    box-shadow: none;
}
.ff-stop-capsule:hover {
    border-color: #FF5577;
    color: #FF5577;
}

/* Recent row button */
.ff-recent-row {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 6px;
    padding: 3px 4px;
    box-shadow: none;
}
.ff-recent-row:hover {
    background-color: rgba(255, 255, 255, 0.05);
}

/* Switch Canopy styling */
switch {
    background-color: #2B2F3B;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 999px;
}
switch:checked {
    background-color: #FF6233;
    border-color: #FF7246;
}
switch slider {
    background-color: #F3F4F7;
    border-radius: 999px;
}

/* Inputs & combos in Settings / Onboarding */
.ff-input {
    background-color: #15171C;
    background-image: none;
    color: #F3F4F7;
    caret-color: #FF7246;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 7px;
    padding: 5px 10px;
    font-size: 12px;
    min-height: 28px;
    box-shadow: none;
}
.ff-input:focus {
    border-color: #FF7246;
}
combobox button.combo {
    background-color: #15171C;
    background-image: none;
    color: #F3F4F7;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 7px;
    padding: 4px 8px;
    font-size: 12px;
    box-shadow: none;
}
combobox button.combo:hover {
    border-color: rgba(255, 114, 70, 0.6);
}
combobox cellview,
combobox button.combo cellview,
combobox button.combo label,
combobox button.combo arrow {
    color: #F3F4F7;
}
window.popup,
window.popup decoration,
menu,
.menu,
.context-menu,
combobox menu,
combobox window.popup {
    background-color: #1D2028;
    background-image: none;
    color: #F3F4F7;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 8px;
    padding: 4px 0;
}
menu menuitem,
.menu menuitem,
combobox menu menuitem {
    background-color: #1D2028;
    background-image: none;
    color: #F3F4F7;
    padding: 6px 12px;
    font-size: 12px;
}
menu menuitem label,
menu menuitem cellview,
combobox menu menuitem label,
combobox menu menuitem cellview {
    color: #F3F4F7;
}
menu menuitem:hover,
menu menuitem:selected,
combobox menu menuitem:hover,
combobox menu menuitem:selected {
    background-color: #FF6233;
    background-image: none;
    color: #FFFFFF;
}
menu menuitem:hover label,
menu menuitem:hover cellview,
menu menuitem:selected label,
menu menuitem:selected cellview,
combobox menu menuitem:hover label,
combobox menu menuitem:hover cellview {
    color: #FFFFFF;
}
menu menuitem:disabled,
menu menuitem:disabled label {
    color: #6D7380;
}
spinbutton,
spinbutton entry,
spinbutton button {
    background-color: #15171C;
    background-image: none;
    color: #F3F4F7;
    border-color: rgba(255, 255, 255, 0.12);
}
tooltip,
tooltip.background,
tooltip label {
    background-color: #1D2028;
    color: #F3F4F7;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 6px;
}
scrollbar {
    background-color: #15171C;
    border: none;
}
scrollbar slider {
    background-color: #353946;
    border-radius: 4px;
    min-width: 6px;
    min-height: 24px;
}
scrollbar slider:hover {
    background-color: #4A5061;
}
.ff-sidebar {
    background-color: #15171C;
    border-right: 1px solid rgba(255, 255, 255, 0.09);
}
.ff-nav-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 7px;
    color: #A4A9B5;
    padding: 7px 10px;
    font-size: 12.5px;
    font-weight: 500;
    box-shadow: none;
}
.ff-nav-btn:hover {
    background-color: rgba(255, 255, 255, 0.05);
    color: #F3F4F7;
}
.ff-nav-btn-active {
    background-color: rgba(255, 114, 70, 0.18);
    color: #FF8F61;
    font-weight: 600;
}
.ff-badge-ready {
    background-color: rgba(56, 201, 139, 0.16);
    border: 1px solid rgba(56, 201, 139, 0.45);
    border-radius: 999px;
    color: #38C98B;
    padding: 1px 8px;
    font-size: 10.5px;
    font-weight: 600;
}
.ff-badge-missing {
    background-color: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 999px;
    color: #A4A9B5;
    padding: 1px 8px;
    font-size: 10.5px;
    font-weight: 600;
}
.ff-hist-row {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 7px;
    padding: 6px 8px;
    box-shadow: none;
}
.ff-hist-row:hover {
    background-color: rgba(255, 255, 255, 0.05);
}
.ff-hist-row-selected {
    background-color: rgba(255, 114, 70, 0.18);
    border: 1px solid rgba(255, 114, 70, 0.45);
}
"""


def send_event(payload: dict) -> None:
    try:
        sys.stdout.write(json.dumps(payload) + "\n")
        sys.stdout.flush()
    except BrokenPipeError:
        Gtk.main_quit()


def set_pointer_cursor(widget: Gtk.Widget) -> None:
    def _apply(w: Gtk.Widget) -> None:
        win = w.get_window()
        if win is not None:
            win.set_cursor(Gdk.Cursor.new_from_name(w.get_display(), "pointer"))

    widget.connect("realize", _apply)
    widget.connect("enter-notify-event", lambda w, _e: (_apply(w), False)[1])


def show_hidden_box(widget: Gtk.Widget) -> None:
    widget.set_no_show_all(False)
    widget.show_all()
    widget.set_no_show_all(True)


def hex_rgb(hex_val: int) -> tuple[float, float, float]:
    return (
        ((hex_val >> 16) & 0xFF) / 255.0,
        ((hex_val >> 8) & 0xFF) / 255.0,
        (hex_val & 0xFF) / 255.0,
    )


def format_duration_ms(ms: int) -> str:
    s = max(0.0, ms / 1000.0)
    if s < 60:
        return f"{s:.1f} s"
    m = int(s // 60)
    rem = int(s % 60)
    return f"{m}:{rem:02d}"


def format_ago(started_ms: int) -> str:
    now_ms = int(time.time() * 1000)
    diff = max(0, (now_ms - started_ms) // 1000)
    if diff < 60:
        return "now"
    if diff < 3600:
        return f"{diff // 60} m"
    if diff < 86400:
        return f"{diff // 3600} h"
    return f"{diff // 86400} d"


class DropMark(Gtk.DrawingArea):
    """Exact Cairo rendering of Freefall's Drop logo (BuddyViews.swift)."""

    def __init__(self, size: int = 18) -> None:
        super().__init__()
        self._size = size
        self.set_size_request(size, size)
        self.connect("draw", self._on_draw)

    def _on_draw(self, _w: Gtk.Widget, cr: cairo.Context) -> bool:
        k = self._size / 28.0
        cr.set_antialias(cairo.ANTIALIAS_BEST)

        # Tangent drop path: tip at (3, 3), circle center (16, 16), r=9
        cx, cy, r = 16.0 * k, 16.0 * k, 9.0 * k
        a0 = math.atan2(7.34 - 16.0, 18.43 - 16.0)
        a1 = math.atan2(18.43 - 16.0, 7.34 - 16.0)

        cr.new_path()
        cr.move_to(3.0 * k, 3.0 * k)
        cr.line_to(18.43 * k, 7.34 * k)
        cr.arc(cx, cy, r, a0, a1)
        cr.close_path()

        # Canopy linear gradient (#FF9C73 -> #FF7246 -> #F0582B)
        grad = cairo.LinearGradient(3.0 * k, 3.0 * k, 25.0 * k, 25.0 * k)
        grad.add_color_stop_rgb(0.0, *hex_rgb(0xFF9C73))
        grad.add_color_stop_rgb(0.5, *hex_rgb(0xFF7246))
        grad.add_color_stop_rgb(1.0, *hex_rgb(0xF0582B))
        cr.set_source(grad)
        cr.fill_preserve()

        # Crisp white rim
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.92)
        cr.set_line_width(max(1.0, 1.4 * k))
        cr.stroke()

        # Soft highlight
        cr.save()
        cr.translate(12.5 * k, 12.5 * k)
        cr.rotate(-math.pi / 4.0)
        cr.scale(4.2 * k, 2.7 * k)
        cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * math.pi)
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.34)
        cr.fill()
        cr.restore()
        return False


class DotIndicator(Gtk.DrawingArea):
    """Crisp 6-8px colored status dot."""

    def __init__(self, size: int = 7, color: int = 0x38C98B) -> None:
        super().__init__()
        self._size = size
        self._color = color
        self.set_size_request(size, size)
        self.set_valign(Gtk.Align.CENTER)
        self.connect("draw", self._on_draw)

    def set_color(self, color: int) -> None:
        if color != self._color:
            self._color = color
            self.queue_draw()

    def _on_draw(self, _w: Gtk.Widget, cr: cairo.Context) -> bool:
        r = self._size / 2.0
        cr.set_source_rgb(*hex_rgb(self._color))
        cr.arc(r, r, r, 0, 2.0 * math.pi)
        cr.fill()
        return False


class MicGlyph(Gtk.DrawingArea):
    """Crisp vector microphone icon (no emoji/font dependency)."""

    def __init__(self, size: int = 16) -> None:
        super().__init__()
        self._size = size
        self._listening = False
        self.set_size_request(size, size)
        self.connect("draw", self._on_draw)

    def set_listening(self, on: bool) -> None:
        if on != self._listening:
            self._listening = on
            self.queue_draw()

    def _on_draw(self, _w: Gtk.Widget, cr: cairo.Context) -> bool:
        s = self._size
        cx = s / 2.0
        if self._listening:
            cr.set_source_rgb(1.0, 1.0, 1.0)
        else:
            cr.set_source_rgb(*hex_rgb(0xFF7246))
        cr.set_line_width(1.5)
        cr.set_line_cap(cairo.LINE_CAP_ROUND)

        # Mic capsule
        w, h = 4.6, 7.6
        x0, y0 = cx - w / 2.0, 2.2
        r = w / 2.0
        cr.new_path()
        cr.arc(cx, y0 + r, r, math.pi, 0)
        cr.arc(cx, y0 + h - r, r, 0, math.pi)
        cr.close_path()
        cr.fill()

        # Cradle arc + stand
        cr.new_path()
        cr.arc(cx, y0 + h - r + 0.5, 4.4, 0.15 * math.pi, 0.85 * math.pi)
        cr.stroke()
        cr.move_to(cx, y0 + h + 2.4)
        cr.line_to(cx, s - 1.5)
        cr.stroke()
        return False


class StepGlyph(Gtk.DrawingArea):
    """Exact Freefall timeline step glyph matching assets/freefall-app-popover-dark.png."""

    def __init__(self, status: str = "done", size: int = 16) -> None:
        super().__init__()
        self._status = status
        self._size = size
        self.set_size_request(size, size)
        self.set_valign(Gtk.Align.CENTER)
        self.connect("draw", self._on_draw)

    def _on_draw(self, _w: Gtk.Widget, cr: cairo.Context) -> bool:
        s = float(self._size)
        c = s / 2.0
        r = s / 2.0 - 1.4
        cr.set_antialias(cairo.ANTIALIAS_BEST)
        st = self._status
        if st == "done":
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0xFF7246), 0.18)
            cr.arc(c, c, r, 0.0, 2.0 * math.pi)
            cr.fill()
            cr.set_source_rgb(*hex_rgb(0xFF7246))
            cr.set_line_width(1.6)
            cr.set_line_cap(cairo.LINE_CAP_ROUND)
            cr.set_line_join(cairo.LINE_JOIN_ROUND)
            cr.move_to(c - 3.2, c + 0.2)
            cr.line_to(c - 0.8, c + 2.6)
            cr.line_to(c + 3.4, c - 2.4)
            cr.stroke()
        elif st in ("active", "waiting"):
            cr.new_path()
            cr.set_source_rgb(*hex_rgb(0xFFBB2E))
            cr.set_line_width(2.0)
            cr.arc(c, c, r - 0.5, 0.0, 2.0 * math.pi)
            cr.stroke()
        elif st == "failed":
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0xFF5577), 0.18)
            cr.arc(c, c, r, 0.0, 2.0 * math.pi)
            cr.fill()
            cr.set_source_rgb(*hex_rgb(0xFF5577))
            cr.set_line_width(1.6)
            cr.set_line_cap(cairo.LINE_CAP_ROUND)
            cr.move_to(c - 2.6, c - 2.6)
            cr.line_to(c + 2.6, c + 2.6)
            cr.move_to(c + 2.6, c - 2.6)
            cr.line_to(c - 2.6, c + 2.6)
            cr.stroke()
        else:
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0x6D7380), 0.75)
            cr.set_line_width(1.4)
            cr.arc(c, c, r - 0.5, 0.0, 2.0 * math.pi)
            cr.stroke()
        return False


class FreefallWindow(Gtk.Window):
    def __init__(self) -> None:
        super().__init__(title="Freefall")
        screen = self.get_screen()
        if screen is not None and screen.is_composited() and screen.get_rgba_visual() is not None:
            self.set_visual(screen.get_rgba_visual())
            self.set_app_paintable(True)
            self.set_decorated(False)
        self.set_default_size(364, 300)
        self.set_size_request(364, -1)
        self.set_resizable(False)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.set_type_hint(Gdk.WindowTypeHint.DIALOG)
        self.get_style_context().add_class("ff-popover")
        self.connect("draw", self._on_window_draw)

        self._updating = False
        self._tray_registered = False
        self._active = False
        self._listening = False
        self._live_on = False
        self._drive_consent = False
        self._current_mode = "dry-run"
        self._presets: list[tuple[str, str]] = []
        self._stt_presets: list[tuple[str, str]] = []
        self._last_esc = 0.0
        self._onboarding_step = "model"
        self._first_focus_done = False
        self._latest_state: dict = {}
        self._current_task_started_ms: int | None = None
        self._answer_text: str | None = None
        self._confirm_id: str | None = None
        self._confirm_deadline = 0.0
        self._confirm_arm_at = 0.0
        self._confirm_timer_id: int | None = None

        self.connect("delete-event", self._on_delete_event)
        self.connect("key-press-event", self._on_key_press)

        root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        root.get_style_context().add_class("ff-popover-shell")
        self.add(root)

        self.stack = Gtk.Stack()
        self.stack.set_homogeneous(False)
        self.stack.set_hhomogeneous(False)
        self.stack.set_vhomogeneous(False)
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(120)
        root.pack_start(self.stack, True, True, 0)

        self.stack.add_named(self._build_popover_page(), "ask")
        self.stack.add_named(self._build_settings_page(), "settings")
        self.stack.add_named(self._build_history_page(), "history")
        self.stack.add_named(self._build_onboarding_page(), "onboarding")
        self.stack.set_visible_child_name("ask")

        # Tick live elapsed timer while a task is running
        GLib.timeout_add(250, self._tick_elapsed)

    # --------------------------------------------------------- Popover (360px)

    def _build_popover_page(self) -> Gtk.Widget:
        outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)

        # Top controls container (horizontal padding 14px matching PopoverView.swift)
        top = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        top.set_margin_start(14)
        top.set_margin_end(14)
        top.set_margin_top(12)
        top.set_margin_bottom(10)
        outer.pack_start(top, False, False, 0)

        # 1. Header (draggable frameless bar): DropMark + "Freefall" ... [status dot] Ready [⚙]
        hdr_ev = Gtk.EventBox()
        hdr_ev.set_visible_window(False)
        hdr_ev.connect("button-press-event", self._on_header_drag)
        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        hdr.set_margin_bottom(10)
        hdr.pack_start(DropMark(18), False, False, 0)
        brand = Gtk.Label(label="Freefall")
        brand.get_style_context().add_class("ff-headline")
        hdr.pack_start(brand, False, False, 0)

        self.gear_btn = Gtk.Button(label="⚙")
        self.gear_btn.get_style_context().add_class("ff-icon-btn")
        self.gear_btn.set_tooltip_text("Settings")
        self.gear_btn.connect("clicked", lambda _b: self._open_settings())
        set_pointer_cursor(self.gear_btn)
        hdr.pack_end(self.gear_btn, False, False, 0)

        status_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=5)
        self.status_dot = DotIndicator(7, 0x38C98B)
        self.status_lbl = Gtk.Label(label="Ready")
        self.status_lbl.get_style_context().add_class("ff-caption")
        status_box.pack_start(self.status_dot, False, False, 0)
        status_box.pack_start(self.status_lbl, False, False, 0)
        hdr.pack_end(status_box, False, False, 4)
        hdr_ev.add(hdr)
        top.pack_start(hdr_ev, False, False, 0)

        # 2. Brain unreachable warning row (hidden when connected)
        self.brain_problem_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.brain_problem_row.set_margin_bottom(10)
        self.brain_problem_lbl = Gtk.Label(label="")
        self.brain_problem_lbl.set_xalign(0.0)
        self.brain_problem_lbl.set_line_wrap(True)
        self.brain_problem_lbl.get_style_context().add_class("ff-callout")
        self.brain_problem_row.pack_start(self.brain_problem_lbl, True, True, 0)
        retry_btn = Gtk.Button(label="Retry")
        retry_btn.get_style_context().add_class("ff-link-btn")
        retry_btn.connect("clicked", lambda _b: send_event({"type": "retry_connect"}))
        set_pointer_cursor(retry_btn)
        self.brain_problem_row.pack_end(retry_btn, False, False, 0)
        top.pack_start(self.brain_problem_row, False, False, 0)
        self.brain_problem_row.set_no_show_all(True)

        # 3. Sending strip: [Canopy dot] "Screen → OmniRoute (gh/claude-haiku-5.5)"
        self.sending_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.sending_row.set_margin_bottom(10)
        self.sending_dot = DotIndicator(6, 0xFF7246)
        self.sending_lbl = Gtk.Label(label="Screen → Local")
        self.sending_lbl.set_xalign(0.0)
        self.sending_lbl.set_ellipsize(Pango.EllipsizeMode.END)
        self.sending_lbl.get_style_context().add_class("ff-callout")
        self.sending_row.pack_start(self.sending_dot, False, False, 0)
        self.sending_row.pack_start(self.sending_lbl, True, True, 0)
        top.pack_start(self.sending_row, False, False, 0)

        # 4. Ask Field with circular Canopy Mic button INSIDE the left
        self.ask_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.ask_box.get_style_context().add_class("ff-ask-box")

        self.mic_btn = Gtk.Button()
        self.mic_glyph = MicGlyph(16)
        self.mic_glyph.set_halign(Gtk.Align.CENTER)
        self.mic_glyph.set_valign(Gtk.Align.CENTER)
        self.mic_btn.add(self.mic_glyph)
        self.mic_btn.get_style_context().add_class("ff-mic-btn")
        self.mic_btn.set_valign(Gtk.Align.CENTER)
        self.mic_btn.set_tooltip_text("Click to talk, or hold Ctrl+Space from any app")
        self.mic_btn.connect("clicked", lambda _b: send_event({"type": "toggle_mic"}))
        set_pointer_cursor(self.mic_btn)
        self.ask_box.pack_start(self.mic_btn, False, False, 0)

        self.ask_entry = Gtk.Entry()
        self.ask_entry.set_placeholder_text("Ask Freefall to do something")
        self.ask_entry.get_style_context().add_class("ff-ask-entry")
        self.ask_entry.connect("activate", self._on_submit)
        self.ask_entry.connect("focus-in-event", self._on_ask_focus_in)
        self.ask_entry.connect("focus-out-event", self._on_ask_focus_out)
        self.ask_box.pack_start(self.ask_entry, True, True, 0)

        # Keycap pill inside the right side of the Ask box (exact match to assets/freefall-app-popover-dark.png)
        self.keycap_lbl = Gtk.Label(label="^Space")
        self.keycap_lbl.set_valign(Gtk.Align.CENTER)
        self.keycap_lbl.get_style_context().add_class("ff-keycap")
        self.keycap_lbl.set_tooltip_text("Hold Ctrl+Space from any app to talk")
        self.ask_box.pack_end(self.keycap_lbl, False, False, 0)
        top.pack_start(self.ask_box, False, False, 0)

        # 6. Live mode toggle row
        live_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        live_row.set_margin_top(10)
        live_row.set_margin_bottom(8)
        self.live_dot = DotIndicator(6, 0x6D7380)
        live_row.pack_start(self.live_dot, False, False, 0)
        live_col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=1)
        l_title = Gtk.Label(label="Live")
        l_title.set_xalign(0.0)
        l_title.get_style_context().add_class("ff-label")
        self.live_sub = Gtk.Label(label="Talk while it watches and acts")
        self.live_sub.set_xalign(0.0)
        self.live_sub.set_ellipsize(Pango.EllipsizeMode.END)
        self.live_sub.get_style_context().add_class("ff-caption")
        live_col.pack_start(l_title, False, False, 0)
        live_col.pack_start(self.live_sub, False, False, 0)
        live_row.pack_start(live_col, True, True, 0)

        self.live_switch = Gtk.Switch()
        self.live_switch.set_valign(Gtk.Align.CENTER)
        self.live_switch.connect("notify::active", self._on_live_toggled)
        set_pointer_cursor(self.live_switch)
        live_row.pack_end(self.live_switch, False, False, 0)
        top.pack_start(live_row, False, False, 0)

        # 7. Segmented 4-mode control (Dry-run | Background | Guide | Drive)
        seg_tray = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        seg_tray.set_homogeneous(True)
        seg_tray.get_style_context().add_class("ff-seg-tray")
        self.mode_buttons: dict[str, Gtk.ToggleButton] = {}
        for key, label in (
            ("dry-run", "Dry-run"),
            ("background", "Background"),
            ("guide", "Guide"),
            ("drive", "Drive"),
        ):
            btn = Gtk.ToggleButton(label=label)
            btn.get_style_context().add_class("ff-seg-btn")
            btn.connect("toggled", self._on_mode_toggled, key)
            set_pointer_cursor(btn)
            seg_tray.pack_start(btn, True, True, 0)
            self.mode_buttons[key] = btn
        top.pack_start(seg_tray, False, False, 0)

        self.mode_note = Gtk.Label(label="Plans steps on your screen without clicking or typing.")
        self.mode_note.set_xalign(0.0)
        self.mode_note.set_line_wrap(True)
        self.mode_note.set_max_width_chars(44)
        self.mode_note.set_margin_top(6)
        self.mode_note.get_style_context().add_class("ff-callout")
        top.pack_start(self.mode_note, False, False, 0)

        # Optional Private-mode target app row (shown in Background mode or when set)
        self.private_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.private_row.set_margin_top(8)
        p_lbl = Gtk.Label(label="App:")
        p_lbl.get_style_context().add_class("ff-caption")
        self.private_entry = Gtk.Entry()
        self.private_entry.set_placeholder_text("e.g. Firefox, Code")
        self.private_entry.get_style_context().add_class("ff-input")
        self.private_entry.connect("changed", self._on_private_changed)
        self.private_row.pack_start(p_lbl, False, False, 0)
        self.private_row.pack_start(self.private_entry, True, True, 0)
        top.pack_start(self.private_row, False, False, 0)
        self.private_row.set_no_show_all(True)

        # Scrollable middle activity area (compact natural height, no empty void)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_propagate_natural_height(True)
        scroll.set_max_content_height(320)
        outer.pack_start(scroll, True, True, 0)

        self.activity_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        scroll.add(self.activity_box)

        # Inline feedback strip (listening / saving notice)
        self.notice_wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.notice_card = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.notice_card.get_style_context().add_class("ff-card-warn")
        self.notice_card.set_margin_start(14)
        self.notice_card.set_margin_end(14)
        self.notice_card.set_margin_bottom(10)
        self.notice_lbl = Gtk.Label(label="")
        self.notice_lbl.set_xalign(0.0)
        self.notice_lbl.set_line_wrap(True)
        self.notice_lbl.get_style_context().add_class("ff-callout")
        self.notice_card.pack_start(self.notice_lbl, True, True, 0)
        self.notice_cancel_btn = Gtk.Button(label="Cancel")
        self.notice_cancel_btn.get_style_context().add_class("ff-stop-capsule")
        self.notice_cancel_btn.connect("clicked", lambda _b: send_event({"type": "stop"}))
        set_pointer_cursor(self.notice_cancel_btn)
        self.notice_card.pack_end(self.notice_cancel_btn, False, False, 0)
        self.notice_wrap.pack_start(self.notice_card, False, False, 0)
        self.activity_box.pack_start(self.notice_wrap, False, False, 0)
        self.notice_wrap.set_no_show_all(True)

        # Confirmation card (only when brain sends confirm.request)
        self.confirm_wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.confirm_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.confirm_card.get_style_context().add_class("ff-card-warn")
        self.confirm_card.set_margin_start(14)
        self.confirm_card.set_margin_end(14)
        self.confirm_card.set_margin_bottom(10)
        self.confirm_title = Gtk.Label(label="Confirm action")
        self.confirm_title.set_xalign(0.0)
        self.confirm_title.get_style_context().add_class("ff-label")
        self.confirm_summary = Gtk.Label(label="")
        self.confirm_summary.set_xalign(0.0)
        self.confirm_summary.set_line_wrap(True)
        self.confirm_summary.get_style_context().add_class("ff-body")
        c_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.confirm_cancel_btn = Gtk.Button(label="Cancel (Esc)")
        self.confirm_cancel_btn.get_style_context().add_class("ff-secondary-btn")
        self.confirm_cancel_btn.connect("clicked", lambda _b: self._reply_confirm(False))
        set_pointer_cursor(self.confirm_cancel_btn)
        self.confirm_allow_btn = Gtk.Button(label="Now")
        self.confirm_allow_btn.get_style_context().add_class("ff-primary-btn")
        self.confirm_allow_btn.connect("clicked", lambda _b: self._reply_confirm(True))
        set_pointer_cursor(self.confirm_allow_btn)
        c_row.pack_end(self.confirm_cancel_btn, False, False, 0)
        c_row.pack_end(self.confirm_allow_btn, False, False, 0)
        self.confirm_card.pack_start(self.confirm_title, False, False, 0)
        self.confirm_card.pack_start(self.confirm_summary, False, False, 0)
        self.confirm_card.pack_start(c_row, False, False, 0)
        self.confirm_wrap.pack_start(self.confirm_card, False, False, 0)
        self.activity_box.pack_start(self.confirm_wrap, False, False, 0)
        self.confirm_wrap.set_no_show_all(True)

        # Answer card (matching PopoverView.answerCard)
        self.answer_wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        div_a = Gtk.Box()
        div_a.get_style_context().add_class("ff-hairline")
        self.answer_wrap.pack_start(div_a, False, False, 0)

        a_pad = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        a_pad.set_margin_start(14)
        a_pad.set_margin_end(14)
        a_pad.set_margin_top(12)
        a_pad.set_margin_bottom(12)
        a_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        a_card.get_style_context().add_class("ff-card")
        self.answer_card_box = a_card

        a_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.answer_hdr_lbl = Gtk.Label(label="ANSWER")
        self.answer_hdr_lbl.get_style_context().add_class("ff-section-hdr")
        a_hdr.pack_start(self.answer_hdr_lbl, False, False, 0)
        dismiss_btn = Gtk.Button(label="Dismiss")
        dismiss_btn.get_style_context().add_class("ff-link-btn")
        dismiss_btn.connect("clicked", lambda _b: send_event({"type": "dismiss_answer"}))
        set_pointer_cursor(dismiss_btn)
        a_hdr.pack_end(dismiss_btn, False, False, 0)
        a_card.pack_start(a_hdr, False, False, 0)

        self.answer_body = Gtk.Label(label="")
        self.answer_body.set_xalign(0.0)
        self.answer_body.set_line_wrap(True)
        self.answer_body.set_max_width_chars(42)
        self.answer_body.set_selectable(True)
        self.answer_body.get_style_context().add_class("ff-body")
        a_card.pack_start(self.answer_body, False, False, 0)

        a_btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        copy_btn = Gtk.Button(label="Copy")
        copy_btn.get_style_context().add_class("ff-secondary-btn")
        copy_btn.connect("clicked", self._on_copy_answer)
        set_pointer_cursor(copy_btn)
        a_btns.pack_start(copy_btn, False, False, 0)

        self.insert_btn = Gtk.Button(label="Insert")
        self.insert_btn.get_style_context().add_class("ff-secondary-btn")
        self.insert_btn.set_tooltip_text("Types the answer into the focused field through safety checks")
        self.insert_btn.connect("clicked", lambda _b: send_event({"type": "insert_answer"}))
        set_pointer_cursor(self.insert_btn)
        a_btns.pack_start(self.insert_btn, False, False, 0)

        self.answer_note_lbl = Gtk.Label(label="")
        self.answer_note_lbl.get_style_context().add_class("ff-caption")
        a_btns.pack_end(self.answer_note_lbl, False, False, 0)
        a_card.pack_start(a_btns, False, False, 0)

        a_pad.pack_start(a_card, False, False, 0)
        self.answer_wrap.pack_start(a_pad, False, False, 0)
        self.activity_box.pack_start(self.answer_wrap, False, False, 0)
        self.answer_wrap.set_no_show_all(True)

        # Now card (live step timeline matching PopoverView.now)
        self.now_wrap = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        div_n = Gtk.Box()
        div_n.get_style_context().add_class("ff-hairline")
        self.now_wrap.pack_start(div_n, False, False, 0)

        n_pad = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        n_pad.set_margin_start(14)
        n_pad.set_margin_end(14)
        n_pad.set_margin_top(12)
        n_pad.set_margin_bottom(12)

        n_sec = Gtk.Label(label="NOW")
        n_sec.set_xalign(0.0)
        n_sec.get_style_context().add_class("ff-section-hdr")
        n_pad.pack_start(n_sec, False, False, 0)

        n_card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        n_card.get_style_context().add_class("ff-card")
        n_top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.now_title = Gtk.Label(label="")
        self.now_title.set_xalign(0.0)
        self.now_title.set_ellipsize(Pango.EllipsizeMode.END)
        self.now_title.get_style_context().add_class("ff-headline")
        n_top.pack_start(self.now_title, True, True, 0)

        self.now_elapsed = Gtk.Label(label="0:00")
        self.now_elapsed.get_style_context().add_class("ff-mono")
        n_top.pack_start(self.now_elapsed, False, False, 0)

        stop_btn = Gtk.Button()
        stop_inner = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=5)
        stop_sq = Gtk.Label(label="■")
        stop_sq.get_style_context().add_class("ff-stop-dot")
        stop_txt = Gtk.Label(label="Stop")
        stop_inner.pack_start(stop_sq, False, False, 0)
        stop_inner.pack_start(stop_txt, False, False, 0)
        stop_btn.add(stop_inner)
        stop_btn.get_style_context().add_class("ff-stop-capsule")
        stop_btn.connect("clicked", lambda _b: send_event({"type": "stop"}))
        set_pointer_cursor(stop_btn)
        n_top.pack_end(stop_btn, False, False, 0)
        n_card.pack_start(n_top, False, False, 0)

        self.now_steps_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        n_card.pack_start(self.now_steps_box, False, False, 0)
        n_pad.pack_start(n_card, False, False, 0)
        self.now_wrap.pack_start(n_pad, False, False, 0)
        self.activity_box.pack_start(self.now_wrap, False, False, 0)
        self.now_wrap.set_no_show_all(True)

        # Recent section (matching PopoverView.recent)
        div_r = Gtk.Box()
        div_r.get_style_context().add_class("ff-hairline")
        self.activity_box.pack_start(div_r, False, False, 0)

        r_pad = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        r_pad.set_margin_start(14)
        r_pad.set_margin_end(14)
        r_pad.set_margin_top(12)
        r_pad.set_margin_bottom(12)

        r_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        r_title = Gtk.Label(label="RECENT")
        r_title.get_style_context().add_class("ff-section-hdr")
        r_hdr.pack_start(r_title, False, False, 0)
        see_all = Gtk.Button(label="See all")
        see_all.get_style_context().add_class("ff-link-btn")
        see_all.connect("clicked", lambda _b: self._open_history())
        set_pointer_cursor(see_all)
        r_hdr.pack_end(see_all, False, False, 0)
        r_pad.pack_start(r_hdr, False, False, 0)

        self.recent_list = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        r_pad.pack_start(self.recent_list, False, False, 0)
        self.activity_box.pack_start(r_pad, False, False, 0)

        # Footer (History  Settings  ...  Quit) matching PopoverView.footer
        div_f = Gtk.Box()
        div_f.get_style_context().add_class("ff-hairline")
        outer.pack_start(div_f, False, False, 0)

        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        footer.set_margin_start(14)
        footer.set_margin_end(14)
        footer.set_margin_top(8)
        footer.set_margin_bottom(8)

        hist_btn = Gtk.Button(label="History")
        hist_btn.get_style_context().add_class("ff-link-btn")
        hist_btn.connect("clicked", lambda _b: self._open_history())
        set_pointer_cursor(hist_btn)
        footer.pack_start(hist_btn, False, False, 0)

        sett_btn = Gtk.Button(label="Settings")
        sett_btn.get_style_context().add_class("ff-link-btn")
        sett_btn.connect("clicked", lambda _b: self._open_settings())
        set_pointer_cursor(sett_btn)
        footer.pack_start(sett_btn, False, False, 0)

        quit_btn = Gtk.Button(label="Quit")
        quit_btn.get_style_context().add_class("ff-link-btn")
        quit_btn.connect("clicked", lambda _b: (send_event({"type": "quit"}), Gtk.main_quit()))
        set_pointer_cursor(quit_btn)
        footer.pack_end(quit_btn, False, False, 0)
        outer.pack_end(footer, False, False, 0)

        return outer

    # --------------------------------------------------------- Settings Page

    def _build_settings_page(self) -> Gtk.Widget:
        outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        hdr.set_margin_start(14)
        hdr.set_margin_end(14)
        hdr.set_margin_top(12)
        hdr.set_margin_bottom(10)
        back = Gtk.Button(label="← Back")
        back.get_style_context().add_class("ff-link-btn")
        back.connect("clicked", lambda _b: self._open_ask())
        set_pointer_cursor(back)
        hdr.pack_start(back, False, False, 0)
        title = Gtk.Label(label="Settings")
        title.get_style_context().add_class("ff-title")
        hdr.pack_start(title, False, False, 4)
        outer.pack_start(hdr, False, False, 0)

        div = Gtk.Box()
        div.get_style_context().add_class("ff-hairline")
        outer.pack_start(div, False, False, 0)

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_min_content_height(330)
        outer.pack_start(scroll, True, True, 0)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        box.set_margin_start(14)
        box.set_margin_end(14)
        box.set_margin_top(12)
        box.set_margin_bottom(12)
        scroll.add(box)

        # Model
        m_lbl = Gtk.Label(label="Model")
        m_lbl.set_xalign(0.0)
        m_lbl.get_style_context().add_class("ff-label")
        box.pack_start(m_lbl, False, False, 0)

        self.settings_combo = Gtk.ComboBoxText()
        self.settings_combo.connect("changed", self._on_settings_combo_changed)
        box.pack_start(self.settings_combo, False, False, 0)

        self.settings_provider_entry = Gtk.Entry()
        self.settings_provider_entry.set_placeholder_text("vendor:model (e.g. openai-compatible:gh/claude-haiku-5.5)")
        self.settings_provider_entry.get_style_context().add_class("ff-input")
        box.pack_start(self.settings_provider_entry, False, False, 0)

        # OpenAI-compatible Base URL (e.g. OmniRoute)
        u_lbl = Gtk.Label(label="OpenAI-compatible Base URL (OmniRoute / vLLM)")
        u_lbl.set_xalign(0.0)
        u_lbl.get_style_context().add_class("ff-caption")
        box.pack_start(u_lbl, False, False, 0)

        self.settings_base_url_entry = Gtk.Entry()
        self.settings_base_url_entry.set_placeholder_text("http://127.0.0.1:20128/v1")
        self.settings_base_url_entry.get_style_context().add_class("ff-input")
        box.pack_start(self.settings_base_url_entry, False, False, 0)

        # Voice / STT
        v_lbl = Gtk.Label(label="Voice — Speech to text")
        v_lbl.set_xalign(0.0)
        v_lbl.get_style_context().add_class("ff-label")
        box.pack_start(v_lbl, False, False, 0)

        self.stt_combo = Gtk.ComboBoxText()
        box.pack_start(self.stt_combo, False, False, 0)

        speak_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        s_lbl = Gtk.Label(label="Speak replies aloud")
        s_lbl.set_xalign(0.0)
        s_lbl.get_style_context().add_class("ff-label")
        speak_row.pack_start(s_lbl, True, True, 0)
        test_btn = Gtk.Button(label="Test")
        test_btn.get_style_context().add_class("ff-secondary-btn")
        test_btn.connect("clicked", lambda _b: send_event({"type": "test_speak"}))
        set_pointer_cursor(test_btn)
        speak_row.pack_end(test_btn, False, False, 0)
        self.speak_switch = Gtk.Switch()
        set_pointer_cursor(self.speak_switch)
        speak_row.pack_end(self.speak_switch, False, False, 0)
        box.pack_start(speak_row, False, False, 0)

        # Safety — Drive mode
        drive_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        d_col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        d_lbl = Gtk.Label(label="Allow Drive mode")
        d_lbl.set_xalign(0.0)
        d_lbl.get_style_context().add_class("ff-label")
        d_sub = Gtk.Label(label="Controls your real mouse & keyboard. Esc twice stops.")
        d_sub.set_xalign(0.0)
        d_sub.set_line_wrap(True)
        d_sub.get_style_context().add_class("ff-caption")
        d_col.pack_start(d_lbl, False, False, 0)
        d_col.pack_start(d_sub, False, False, 0)
        drive_row.pack_start(d_col, True, True, 0)
        self.drive_switch = Gtk.Switch()
        self.drive_switch.set_valign(Gtk.Align.CENTER)
        set_pointer_cursor(self.drive_switch)
        drive_row.pack_end(self.drive_switch, False, False, 0)
        box.pack_start(drive_row, False, False, 0)

        # Overlay Buddy & Drawings toggles
        buddy_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        b_lbl = Gtk.Label(label="Show floating Drop buddy")
        b_lbl.set_xalign(0.0)
        b_lbl.get_style_context().add_class("ff-label")
        buddy_row.pack_start(b_lbl, True, True, 0)
        self.buddy_switch = Gtk.Switch()
        set_pointer_cursor(self.buddy_switch)
        buddy_row.pack_end(self.buddy_switch, False, False, 0)
        box.pack_start(buddy_row, False, False, 0)

        draw_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        dr_lbl = Gtk.Label(label="Let Freefall draw on screen")
        dr_lbl.set_xalign(0.0)
        dr_lbl.get_style_context().add_class("ff-label")
        draw_row.pack_start(dr_lbl, True, True, 0)
        self.draw_switch = Gtk.Switch()
        set_pointer_cursor(self.draw_switch)
        draw_row.pack_end(self.draw_switch, False, False, 0)
        box.pack_start(draw_row, False, False, 0)

        # Memory toggle
        mem_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        mem_lbl = Gtk.Label(label="Remember recent tasks (local memory)")
        mem_lbl.set_xalign(0.0)
        mem_lbl.get_style_context().add_class("ff-label")
        mem_row.pack_start(mem_lbl, True, True, 0)
        self.memory_switch = Gtk.Switch()
        set_pointer_cursor(self.memory_switch)
        mem_row.pack_end(self.memory_switch, False, False, 0)
        box.pack_start(mem_row, False, False, 0)

        # Private app
        p_lbl = Gtk.Label(label="Private-mode app (optional)")
        p_lbl.set_xalign(0.0)
        p_lbl.get_style_context().add_class("ff-caption")
        box.pack_start(p_lbl, False, False, 0)
        self.settings_private_entry = Gtk.Entry()
        self.settings_private_entry.set_placeholder_text("Leave blank for full screen")
        self.settings_private_entry.get_style_context().add_class("ff-input")
        box.pack_start(self.settings_private_entry, False, False, 0)

        # API Key
        k_lbl = Gtk.Label(label="API key (keyring only, never on disk)")
        k_lbl.set_xalign(0.0)
        k_lbl.get_style_context().add_class("ff-caption")
        box.pack_start(k_lbl, False, False, 0)
        self.api_key_entry = Gtk.Entry()
        self.api_key_entry.set_visibility(False)
        self.api_key_entry.set_placeholder_text("Optional — paste key to save")
        self.api_key_entry.get_style_context().add_class("ff-input")
        box.pack_start(self.api_key_entry, False, False, 0)

        self.settings_note = Gtk.Label(label="")
        self.settings_note.set_xalign(0.0)
        self.settings_note.set_line_wrap(True)
        self.settings_note.get_style_context().add_class("ff-caption")
        box.pack_start(self.settings_note, False, False, 0)

        div_b = Gtk.Box()
        div_b.get_style_context().add_class("ff-hairline")
        outer.pack_start(div_b, False, False, 0)

        btn_bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        btn_bar.set_margin_start(14)
        btn_bar.set_margin_end(14)
        btn_bar.set_margin_top(10)
        btn_bar.set_margin_bottom(10)
        save_btn = Gtk.Button(label="Save & Restart Brain")
        save_btn.get_style_context().add_class("ff-primary-btn")
        save_btn.connect("clicked", self._on_save_settings)
        set_pointer_cursor(save_btn)
        btn_bar.pack_end(save_btn, False, False, 0)
        outer.pack_end(btn_bar, False, False, 0)

        return outer

    # --------------------------------------------------------- History Page

    def _build_history_page(self) -> Gtk.Widget:
        outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)

        hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        hdr.set_margin_start(14)
        hdr.set_margin_end(14)
        hdr.set_margin_top(12)
        hdr.set_margin_bottom(10)
        back = Gtk.Button(label="← Back")
        back.get_style_context().add_class("ff-link-btn")
        back.connect("clicked", lambda _b: self._open_ask())
        set_pointer_cursor(back)
        hdr.pack_start(back, False, False, 0)
        title = Gtk.Label(label="History")
        title.get_style_context().add_class("ff-title")
        hdr.pack_start(title, False, False, 4)
        outer.pack_start(hdr, False, False, 0)

        div = Gtk.Box()
        div.get_style_context().add_class("ff-hairline")
        outer.pack_start(div, False, False, 0)

        search = Gtk.Entry()
        search.set_placeholder_text("Search tasks...")
        search.get_style_context().add_class("ff-input")
        search.set_margin_start(14)
        search.set_margin_end(14)
        search.set_margin_top(10)
        search.set_margin_bottom(8)
        search.connect("changed", lambda e: self._rebuild_history_view(e.get_text()))
        self.history_search = search
        outer.pack_start(search, False, False, 0)

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_min_content_height(320)
        outer.pack_start(scroll, True, True, 0)

        self.history_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.history_box.set_margin_start(14)
        self.history_box.set_margin_end(14)
        self.history_box.set_margin_bottom(14)
        scroll.add(self.history_box)

        return outer

    # --------------------------------------------------------- Onboarding Page

    def _build_onboarding_page(self) -> Gtk.Widget:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        box.set_margin_start(18)
        box.set_margin_end(18)
        box.set_margin_top(18)
        box.set_margin_bottom(16)

        h = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        h.pack_start(DropMark(24), False, False, 0)
        self.onb_heading = Gtk.Label(label="Welcome to Freefall")
        self.onb_heading.get_style_context().add_class("ff-title")
        h.pack_start(self.onb_heading, False, False, 0)
        box.pack_start(h, False, False, 0)

        self.onb_body = Gtk.Label(
            label="Pick the model you want to use. Freefall starts in safe Dry-run mode so you see every step before it acts."
        )
        self.onb_body.set_xalign(0.0)
        self.onb_body.set_line_wrap(True)
        self.onb_body.get_style_context().add_class("ff-callout")
        box.pack_start(self.onb_body, False, False, 0)

        self.onb_combo = Gtk.ComboBoxText()
        box.pack_start(self.onb_combo, False, False, 0)

        self.onb_disclosure_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.onb_disclosure_box.get_style_context().add_class("ff-card-warn")
        self.onb_disclosure_lbl = Gtk.Label(label="")
        self.onb_disclosure_lbl.set_xalign(0.0)
        self.onb_disclosure_lbl.set_line_wrap(True)
        self.onb_disclosure_lbl.get_style_context().add_class("ff-body")
        self.onb_disclosure_box.pack_start(self.onb_disclosure_lbl, False, False, 0)
        box.pack_start(self.onb_disclosure_box, False, False, 0)
        self.onb_disclosure_box.set_no_show_all(True)

        box.pack_start(Gtk.Box(), True, True, 0)

        btn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.onb_back_btn = Gtk.Button(label="Back")
        self.onb_back_btn.get_style_context().add_class("ff-secondary-btn")
        self.onb_back_btn.connect("clicked", self._on_onboarding_back)
        set_pointer_cursor(self.onb_back_btn)
        btn_row.pack_start(self.onb_back_btn, False, False, 0)
        self.onb_back_btn.set_no_show_all(True)

        self.onb_next_btn = Gtk.Button(label="Continue")
        self.onb_next_btn.get_style_context().add_class("ff-primary-btn")
        self.onb_next_btn.connect("clicked", self._on_onboarding_next)
        set_pointer_cursor(self.onb_next_btn)
        btn_row.pack_end(self.onb_next_btn, False, False, 0)
        box.pack_end(btn_row, False, False, 0)

        return box

    # --------------------------------------------------------- Events

    def _on_window_draw(self, _w: Gtk.Widget, cr: cairo.Context) -> bool:
        if self.get_app_paintable():
            cr.set_operator(cairo.OPERATOR_SOURCE)
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.0)
            cr.paint()
            cr.set_operator(cairo.OPERATOR_OVER)
        return False

    def _on_header_drag(self, _w: Gtk.Widget, ev: Gdk.EventButton) -> bool:
        if ev.button == 1:
            self.begin_move_drag(ev.button, int(ev.x_root), int(ev.y_root), ev.time)
            return True
        return False

    def _on_ask_focus_in(self, _w: Gtk.Widget, _ev: Gdk.Event) -> bool:
        self.ask_box.get_style_context().add_class("ff-ask-box-focused")
        return False

    def _on_ask_focus_out(self, _w: Gtk.Widget, _ev: Gdk.Event) -> bool:
        self.ask_box.get_style_context().remove_class("ff-ask-box-focused")
        return False

    def _on_delete_event(self, _w: Gtk.Widget, _ev: Gdk.Event) -> bool:
        if self._tray_registered:
            self.hide()
            send_event({"type": "hidden"})
            return True
        send_event({"type": "quit"})
        Gtk.main_quit()
        return False

    def _on_key_press(self, _w: Gtk.Widget, ev: Gdk.EventKey) -> bool:
        if ev.keyval == Gdk.KEY_Escape:
            if self._confirm_id is not None:
                self._reply_confirm(False)
                return True
            now = time.monotonic()
            double = (now - self._last_esc) <= 1.0
            self._last_esc = now
            send_event({"type": "escape", "double": double})
            return True
        return False

    def _open_ask(self) -> None:
        self.stack.set_visible_child_name("ask")
        self.ask_entry.grab_focus()

    def _open_settings(self) -> None:
        if hasattr(self, "on_open_settings") and callable(self.on_open_settings):
            self.on_open_settings()
        else:
            self.stack.set_visible_child_name("settings")

    def _open_history(self) -> None:
        if hasattr(self, "on_open_history") and callable(self.on_open_history):
            self.on_open_history()
        else:
            self._rebuild_history_view(self.history_search.get_text())
            self.stack.set_visible_child_name("history")

    def _on_submit(self, _entry: Gtk.Entry) -> None:
        text = self.ask_entry.get_text().strip()
        if not text:
            return
        self.ask_entry.set_text("")
        send_event({"type": "submit", "prompt": text, "replay": False})

    def _on_live_toggled(self, sw: Gtk.Switch, _pspec: object) -> None:
        if self._updating:
            return
        send_event({"type": "toggle_live", "on": sw.get_active()})

    def _on_mode_toggled(self, btn: Gtk.ToggleButton, mode: str) -> None:
        if self._updating:
            return
        if not btn.get_active():
            if mode == self._current_mode:
                self._updating = True
                btn.set_active(True)
                self._updating = False
            return
        send_event({"type": "set_mode", "mode": mode})

    def _on_private_changed(self, entry: Gtk.Entry) -> None:
        if self._updating:
            return
        send_event({"type": "set_private", "app": entry.get_text().strip()})

    def _on_copy_answer(self, _btn: Gtk.Button) -> None:
        if not self._answer_text:
            return
        cb = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        cb.set_text(self._answer_text, -1)
        cb.store()
        self.answer_note_lbl.set_text("Copied")

    def _on_settings_combo_changed(self, combo: Gtk.ComboBoxText) -> None:
        if self._updating:
            return
        idx = combo.get_active()
        if 0 <= idx < len(self._presets):
            self.settings_provider_entry.set_text(self._presets[idx][1])

    def _on_save_settings(self, _btn: Gtk.Button) -> None:
        provider = self.settings_provider_entry.get_text().strip()
        stt_idx = self.stt_combo.get_active()
        stt = self._stt_presets[stt_idx][1] if 0 <= stt_idx < len(self._stt_presets) else "whisper:small"
        api_key = self.api_key_entry.get_text()
        self.api_key_entry.set_text("")
        self.settings_note.set_text("Saving and restarting brain...")
        send_event(
            {
                "type": "save_settings",
                "provider": provider,
                "stt": stt,
                "private_app": self.settings_private_entry.get_text().strip(),
                "allow_drive": self.drive_switch.get_active(),
                "speak_replies": self.speak_switch.get_active(),
                "show_buddy": self.buddy_switch.get_active(),
                "drawing_on": self.draw_switch.get_active(),
                "memory_enabled": self.memory_switch.get_active(),
                "openai_compatible_base_url": self.settings_base_url_entry.get_text().strip(),
                "api_key": api_key,
            }
        )

    def _on_onboarding_next(self, _btn: Gtk.Button) -> None:
        if self._onboarding_step == "model":
            idx = self.onb_combo.get_active()
            provider = self._presets[idx][1] if 0 <= idx < len(self._presets) else "fake:demo"
            self._onboarding_step = "disclosure"
            self.onb_heading.set_text("Before Freefall starts")
            self.onb_body.set_text("What Freefall sends while a task runs:")
            self.onb_combo.hide()
            self.onb_disclosure_lbl.set_text(
                f"Active model: {provider}\n"
                "Freefall shares your screen only while a task runs. Password fields are blacked out locally. Press Esc twice anytime to stop."
            )
            show_hidden_box(self.onb_disclosure_box)
            self.onb_back_btn.set_no_show_all(False)
            self.onb_back_btn.show()
            self.onb_back_btn.set_no_show_all(True)
            self.onb_next_btn.set_label("I understand")
        else:
            idx = self.onb_combo.get_active()
            provider = self._presets[idx][1] if 0 <= idx < len(self._presets) else "fake:demo"
            send_event({"type": "accept_onboarding", "provider": provider})

    def _on_onboarding_back(self, _btn: Gtk.Button) -> None:
        self._onboarding_step = "model"
        self.onb_heading.set_text("Welcome to Freefall")
        self.onb_body.set_text(
            "Pick the model you want to use. Freefall starts in safe Dry-run mode so you see every step before it acts."
        )
        self.onb_combo.show()
        self.onb_disclosure_box.hide()
        self.onb_back_btn.hide()
        self.onb_next_btn.set_label("Continue")

    # --------------------------------------------------------- Confirmations

    def _show_confirm(self, msg: dict) -> None:
        self._confirm_id = msg.get("confirm_id", "")
        summary = msg.get("summary", "Confirm action")
        timeout_s = float(msg.get("timeout_s", 30.0))
        now = time.monotonic()
        self._confirm_deadline = now + max(5.0, timeout_s)
        self._confirm_arm_at = now + 0.25
        self.confirm_summary.set_text(summary)
        self.confirm_allow_btn.set_sensitive(False)
        show_hidden_box(self.confirm_wrap)
        # Force the confirmation window above fullscreen/focused apps on X11/Wayland
        self.set_keep_above(True)
        self.set_urgency_hint(True)
        self.show()
        self.deiconify()
        self.present_with_time(Gdk.CURRENT_TIME)
        if self._confirm_timer_id is not None:
            GLib.source_remove(self._confirm_timer_id)
        self._confirm_timer_id = GLib.timeout_add(100, self._tick_confirm)

    def _tick_confirm(self) -> bool:
        if self._confirm_id is None:
            self._confirm_timer_id = None
            return False
        now = time.monotonic()
        rem = self._confirm_deadline - now
        if rem <= 0:
            self._reply_confirm(False)
            return False
        self.confirm_title.set_text(f"Confirm action ({int(rem + 0.99)}s)")
        if now >= self._confirm_arm_at:
            self.confirm_allow_btn.set_sensitive(True)
        return True

    def _reply_confirm(self, approved: bool) -> None:
        if self._confirm_id is None:
            return
        cid = self._confirm_id
        self._confirm_id = None
        if self._confirm_timer_id is not None:
            GLib.source_remove(self._confirm_timer_id)
            self._confirm_timer_id = None
        self.confirm_wrap.hide()
        self.set_keep_above(False)
        self.set_urgency_hint(False)
        send_event({"type": "confirm_reply", "confirm_id": cid, "approved": approved})

    def _tick_elapsed(self) -> bool:
        if self._current_task_started_ms is not None and self.now_wrap.get_visible():
            elapsed_ms = max(0, int(time.time() * 1000) - self._current_task_started_ms)
            secs = elapsed_ms // 1000
            self.now_elapsed.set_text(f"{secs // 60}:{secs % 60:02d}")
        return True

    # --------------------------------------------------------- State Sync

    def apply_message(self, msg: dict) -> bool:
        kind = msg.get("type")
        if kind == "quit":
            Gtk.main_quit()
            return False
        if kind == "toggle_visible":
            if self.get_visible():
                self.hide()
            else:
                self.show_all()
                self.present()
                self.ask_entry.grab_focus()
            return False
        if kind == "open_window":
            w = msg.get("window")
            self.show_all()
            self.present()
            if w == "settings":
                self._open_settings()
            elif w == "history":
                self._open_history()
            else:
                self._open_ask()
            return False
        if kind == "confirm":
            self._show_confirm(msg)
            return False
        if kind != "state":
            return False

        self._latest_state = msg
        self._updating = True
        try:
            self._tray_registered = bool(msg.get("tray_registered", False))
            self._active = bool(msg.get("active", False))
            self._listening = bool(msg.get("listening", False))
            self._live_on = bool(msg.get("live_on", False))
            self._drive_consent = bool(msg.get("drive_consent", False))
            self._current_mode = msg.get("mode", "dry-run")
            conn_status = msg.get("conn_status", "connected")
            conn_detail = msg.get("conn_detail")
            status_label = msg.get("status_label", "Idle")
            provider = msg.get("provider", "fake:demo")
            stt = msg.get("stt", "whisper:small")
            private_app = msg.get("private_app") or ""

            # Header status dot + word (matching PopoverView.statusText)
            live_detail = msg.get("live_detail") or ""
            if conn_status == "unreachable":
                self.status_lbl.set_text("Not reachable")
                self.status_dot.set_color(0xFF5577)
            elif conn_status == "connecting":
                self.status_lbl.set_text("Connecting")
                self.status_dot.set_color(0xFFBB2E)
            elif self._listening or (self._live_on and live_detail.startswith("Hearing")):
                self.status_lbl.set_text("Listening")
                self.status_dot.set_color(0xFF7246)
            elif self._active:
                self.status_lbl.set_text(status_label)
                self.status_dot.set_color(0xFF7246)
            elif self._live_on:
                self.status_lbl.set_text("Live")
                self.status_dot.set_color(0xFF7246)
            else:
                self.status_lbl.set_text("Ready")
                self.status_dot.set_color(0x38C98B)

            # Brain unreachable notice vs Sending strip
            if conn_status != "connected" and conn_detail:
                self.brain_problem_lbl.set_text(conn_detail)
                show_hidden_box(self.brain_problem_row)
                self.sending_row.hide()
            else:
                self.brain_problem_row.hide()
                self.sending_lbl.set_text(msg.get("sending_text") or f"Screen → {provider}")
                self.sending_row.show()

            # Mic circle button inside Ask box
            mctx = self.mic_btn.get_style_context()
            self.mic_glyph.set_listening(self._listening)
            if self._listening:
                mctx.remove_class("ff-mic-btn")
                mctx.add_class("ff-mic-btn-listening")
                self.mic_btn.set_tooltip_text("Click to send voice, or press Esc to cancel")
            else:
                mctx.remove_class("ff-mic-btn-listening")
                mctx.add_class("ff-mic-btn")
                self.mic_btn.set_tooltip_text(f"Talk: click or hold {msg.get('ptt_shortcut', 'Ctrl+Space')}")
            self.mic_btn.set_sensitive(not self._active or self._listening)
            shortcut = msg.get("ptt_shortcut", "Ctrl+Space")
            self.keycap_lbl.set_text("^Space" if shortcut == "Ctrl+Space" else shortcut)

            # Live toggle
            self.live_switch.set_active(self._live_on)
            self.live_dot.set_color(0xFF7246 if self._live_on else 0x6D7380)
            live_detail = msg.get("live_detail")
            self.live_sub.set_text(
                (live_detail or "Listening and watching") if self._live_on else "Talk while it watches and acts"
            )

            # Segmented modes + note
            for k, btn in self.mode_buttons.items():
                btn.set_active(k == self._current_mode)
                btn.set_sensitive(not self._active)
            notes = {
                "dry-run": "Plans steps on your screen without clicking or typing.",
                "background": "Works inside the target app without moving your pointer.",
                "guide": "Explains, points and draws on screen; never acts.",
                "drive": "Controls your real mouse and keyboard. Move mouse or Esc twice to stop.",
            }
            self.mode_note.set_text(notes.get(self._current_mode, ""))

            if self._current_mode == "background" or bool(private_app):
                show_hidden_box(self.private_row)
            else:
                self.private_row.hide()
            if self.private_entry.get_text() != private_app and not self.private_entry.has_focus():
                self.private_entry.set_text(private_app)

            # Inline notice (e.g. Listening... or Saving...)
            feedback = msg.get("feedback")
            if feedback:
                self.notice_lbl.set_text(feedback)
                nctx = self.notice_card.get_style_context()
                nctx.remove_class("ff-card-warn")
                nctx.remove_class("ff-card-error")
                nctx.add_class("ff-card-error" if msg.get("feedback_is_error") else "ff-card-warn")
                show_hidden_box(self.notice_wrap)
                self.notice_cancel_btn.set_visible(self._listening)
            else:
                self.notice_wrap.hide()

            # Answer card
            ans = msg.get("answer")
            is_prob = bool(msg.get("answer_is_problem", False))
            self._answer_text = ans
            if ans:
                self.answer_hdr_lbl.set_text("WHAT HAPPENED" if is_prob else "ANSWER")
                self.answer_body.set_text(ans)
                self.insert_btn.set_visible(not is_prob)
                self.answer_note_lbl.set_text(msg.get("answer_note") or "")
                show_hidden_box(self.answer_wrap)
                self.insert_btn.set_visible(not is_prob)
            else:
                self.answer_wrap.hide()

            # Now timeline card
            cur = msg.get("current_task")
            if isinstance(cur, dict):
                self._current_task_started_ms = int(cur.get("started_ms") or int(time.time() * 1000))
                self.now_title.set_text(cur.get("title") or "Working...")
                self._rebuild_now_steps(cur.get("steps") or [])
                show_hidden_box(self.now_wrap)
            else:
                self._current_task_started_ms = None
                self.now_wrap.hide()

            # Recent tasks
            self._rebuild_recent(msg.get("recent_tasks") or [])

            # Presets & Settings widgets
            presets = msg.get("presets")
            if isinstance(presets, list) and presets:
                new_p = [(str(p[0]), str(p[1])) for p in presets]
                if new_p != self._presets:
                    self._presets = new_p
                    self._rebuild_combos(provider)
            stt_presets = msg.get("stt_presets")
            if isinstance(stt_presets, list) and stt_presets:
                new_s = [(str(p[0]), str(p[1])) for p in stt_presets]
                if new_s != self._stt_presets or self.stt_combo.get_active() == -1:
                    self._stt_presets = new_s
                    self._rebuild_stt_combo(stt)

            if not self.settings_provider_entry.has_focus():
                self.settings_provider_entry.set_text(provider)
            if not self.settings_private_entry.has_focus():
                self.settings_private_entry.set_text(private_app)
            base_url = msg.get("openai_compatible_base_url") or ""
            if not self.settings_base_url_entry.has_focus():
                self.settings_base_url_entry.set_text(base_url)
            self.drive_switch.set_active(self._drive_consent)
            self.speak_switch.set_active(bool(msg.get("speak_replies", False)))
            self.buddy_switch.set_active(bool(msg.get("show_buddy", True)))
            self.draw_switch.set_active(bool(msg.get("drawing_on", True)))
            self.memory_switch.set_active(bool(msg.get("memory_enabled", False)))

            if self.stack.get_visible_child_name() == "settings" and feedback:
                self.settings_note.set_text(feedback)

            # View switch
            want_view = msg.get("view", "ask")
            if want_view == "onboarding":
                self.stack.set_visible_child_name("onboarding")
            elif want_view == "settings":
                self._open_settings()
            elif want_view == "history":
                self._open_history()
            else:
                if self.stack.get_visible_child_name() == "onboarding":
                    self._open_ask()
                elif not self._first_focus_done and self.stack.get_visible_child_name() == "ask":
                    self._first_focus_done = True
                    self.ask_entry.grab_focus()
        finally:
            self._updating = False
        return False

    def _rebuild_now_steps(self, steps: list[dict]) -> None:
        for child in self.now_steps_box.get_children():
            self.now_steps_box.remove(child)
        if not steps:
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            row.pack_start(StepGlyph("active", 16), False, False, 0)
            lbl = Gtk.Label(label="Watching screen & thinking...")
            lbl.set_xalign(0.0)
            lbl.get_style_context().add_class("ff-callout")
            row.pack_start(lbl, True, True, 0)
            self.now_steps_box.pack_start(row, False, False, 0)
            return
        for s in steps[-6:]:
            st = str(s.get("status", "active"))
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            row.pack_start(StepGlyph(st, 16), False, False, 0)
            lbl = Gtk.Label(label=str(s.get("text", "")))
            lbl.set_xalign(0.0)
            lbl.set_ellipsize(Pango.EllipsizeMode.END)
            lbl.get_style_context().add_class("ff-headline" if st == "active" else "ff-body")
            row.pack_start(lbl, True, True, 0)
            dur = int(s.get("duration_ms") or 0)
            if dur > 0:
                dl = Gtk.Label(label=format_duration_ms(dur))
                dl.get_style_context().add_class("ff-mono")
                row.pack_end(dl, False, False, 0)
            self.now_steps_box.pack_start(row, False, False, 0)

    def _rebuild_recent(self, tasks: list[dict]) -> None:
        for child in self.recent_list.get_children():
            self.recent_list.remove(child)
        if not tasks:
            empty = Gtk.Label(label="Nothing yet. Ask for something above.")
            empty.set_xalign(0.0)
            empty.get_style_context().add_class("ff-callout")
            self.recent_list.pack_start(empty, False, False, 2)
            self.recent_list.show_all()
            return
        for t in tasks[:4]:
            btn = Gtk.Button()
            btn.get_style_context().add_class("ff-recent-row")
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            color = 0x38C98B if t.get("landed") else 0xFF5577
            row.pack_start(DotIndicator(7, color), False, False, 0)
            tl = Gtk.Label(label=str(t.get("title", "")))
            tl.set_xalign(0.0)
            tl.set_ellipsize(Pango.EllipsizeMode.MIDDLE)
            tl.get_style_context().add_class("ff-body")
            row.pack_start(tl, True, True, 0)
            dur = Gtk.Label(label=format_duration_ms(int(t.get("duration_ms") or 0)))
            dur.get_style_context().add_class("ff-mono")
            row.pack_start(dur, False, False, 0)
            ago = Gtk.Label(label=format_ago(int(t.get("started_ms") or 0)))
            ago.get_style_context().add_class("ff-ink3")
            row.pack_end(ago, False, False, 0)
            btn.add(row)
            btn.connect("clicked", lambda _b: self._open_history())
            set_pointer_cursor(btn)
            self.recent_list.pack_start(btn, False, False, 0)
        self.recent_list.show_all()

    def _rebuild_history_view(self, query: str) -> None:
        for child in self.history_box.get_children():
            self.history_box.remove(child)
        tasks = self._latest_state.get("recent_tasks") or []
        q = query.strip().lower()
        filtered = [t for t in tasks if not q or q in str(t.get("title", "")).lower()]
        if not filtered:
            empty = Gtk.Label(label="No tasks yet." if not q else "No matching tasks.")
            empty.set_xalign(0.0)
            empty.get_style_context().add_class("ff-callout")
            self.history_box.pack_start(empty, False, False, 6)
            self.history_box.show_all()
            return
        for t in filtered[:30]:
            card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            card.get_style_context().add_class("ff-card")
            top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
            top.pack_start(DotIndicator(7, 0x38C98B if t.get("landed") else 0xFF5577), False, False, 0)
            tl = Gtk.Label(label=str(t.get("title", "")))
            tl.set_xalign(0.0)
            tl.set_ellipsize(Pango.EllipsizeMode.END)
            tl.get_style_context().add_class("ff-label")
            top.pack_start(tl, True, True, 0)
            meta = Gtk.Label(
                label=f"{t.get('mode', '')} · {format_duration_ms(int(t.get('duration_ms') or 0))}"
            )
            meta.get_style_context().add_class("ff-mono")
            top.pack_end(meta, False, False, 0)
            card.pack_start(top, False, False, 0)

            for s in (t.get("steps") or [])[:5]:
                sl = Gtk.Label(label=f"  • {s.get('text', '')}")
                sl.set_xalign(0.0)
                sl.set_ellipsize(Pango.EllipsizeMode.END)
                sl.get_style_context().add_class("ff-caption")
                card.pack_start(sl, False, False, 0)

            actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            title_str = str(t.get("title", ""))
            replay_btn = Gtk.Button(label="Replay in Dry-run")
            replay_btn.get_style_context().add_class("ff-secondary-btn")
            replay_btn.connect(
                "clicked",
                lambda _b, prompt=title_str: (
                    send_event({"type": "set_mode", "mode": "dry-run"}),
                    send_event({"type": "submit", "prompt": prompt, "replay": True}),
                    self._open_ask(),
                ),
            )
            set_pointer_cursor(replay_btn)
            actions.pack_start(replay_btn, False, False, 0)
            card.pack_start(actions, False, False, 0)
            self.history_box.pack_start(card, False, False, 0)
        self.history_box.show_all()

    def _rebuild_combos(self, active_provider: str) -> None:
        for combo in (self.onb_combo, self.settings_combo):
            combo.remove_all()
            active_idx = 0
            for i, (label, spec) in enumerate(self._presets):
                combo.append_text(f"{label}  ({spec})")
                if spec == active_provider:
                    active_idx = i
            combo.set_active(active_idx)

    def _rebuild_stt_combo(self, active_stt: str) -> None:
        self.stt_combo.remove_all()
        active_idx = 0
        for i, (label, spec) in enumerate(self._stt_presets):
            self.stt_combo.append_text(f"{label}  ({spec})")
            if spec == active_stt:
                active_idx = i
        self.stt_combo.set_active(active_idx)


def _rounded_rect(cr: cairo.Context, x: float, y: float, w: float, h: float, r: float) -> None:
    r = min(r, w / 2.0, h / 2.0)
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi / 2.0, 0.0)
    cr.arc(x + w - r, y + h - r, r, 0.0, math.pi / 2.0)
    cr.arc(x + r, y + h - r, r, math.pi / 2.0, math.pi)
    cr.arc(x + r, y + r, r, math.pi, 1.5 * math.pi)
    cr.close_path()


class FreefallOverlay(Gtk.Window):
    """Transparent click-through full-screen Cairo overlay matching macOS
    Overlay.swift, BuddyViews.swift, Flight.swift, and DrawOverlay.swift.

    Renders:
    - Animated Canopy orange Drop Buddy (cursor follow, mic pulse rings,
      parabolic flight with dotted orange trail, click ripples, done burst)
    - Floating dark frosted Speech Pill beside the Buddy
    - Real on-screen Guide x-draw annotations (boxes, circles, arrows, steps,
      labels, freehand strokes, and answer cards)
    """

    def __init__(self) -> None:
        super().__init__(type=Gtk.WindowType.POPUP)
        screen = self.get_screen()
        visual = screen.get_rgba_visual()
        if visual is not None:
            self.set_visual(visual)
        self.set_app_paintable(True)
        self.set_decorated(False)
        self.set_skip_taskbar_hint(True)
        self.set_skip_pager_hint(True)
        self.set_accept_focus(False)
        self.set_focus_on_map(False)
        self.set_keep_above(True)
        self.set_type_hint(Gdk.WindowTypeHint.NOTIFICATION)

        # Cover the full virtual desktop across all monitors.
        self._origin_x = 0
        self._origin_y = 0
        self._width = max(1, screen.get_width())
        self._height = max(1, screen.get_height())
        self.move(0, 0)
        self.set_default_size(self._width, self._height)
        self.resize(self._width, self._height)

        self._show_buddy = True
        self._follow_cursor = True
        self._state = "idle"
        self._pill_text: str | None = None
        self._mic_level = 0.0
        self._mic_smooth = 0.0
        self._draw_items: list[dict] = []

        # Buddy position & parabolic flight state
        self._x = 320.0
        self._y = 240.0
        self._flight: dict | None = None  # {x0,y0,x1,y1,t0,dur,click}
        self._trail: list[tuple[float, float, float]] = []  # (x, y, t)
        self._ripple: tuple[float, float, float] | None = None  # (x, y, t0)
        self._burst_t0: float | None = None
        self._t0 = time.monotonic()

        self.connect("realize", self._make_click_through)
        self.connect("size-allocate", lambda _w, _a: self._make_click_through(self))
        self.connect("draw", self._on_draw)

        GLib.timeout_add(33, self._tick)  # ~30fps smooth animation, zero-work when hidden

    def _make_click_through(self, _w: Gtk.Widget) -> None:
        empty = cairo.Region()
        self.input_shape_combine_region(empty)
        gdk_win = self.get_window()
        if gdk_win is not None:
            gdk_win.input_shape_combine_region(empty, 0, 0)

    def apply_message(self, msg: dict) -> bool:
        kind = msg.get("type")
        now = time.monotonic()
        if kind == "overlay_state":
            prev_state = self._state
            self._show_buddy = bool(msg.get("show_buddy", True))
            self._follow_cursor = bool(msg.get("follow_cursor", True))
            self._state = str(msg.get("state", "idle"))
            self._pill_text = msg.get("pill")
            if self._state == "done" and prev_state != "done":
                self._burst_t0 = now
            if self._state != "listening":
                self._mic_level = 0.0
            self._sync_visibility()
            self.queue_draw()
        elif kind == "overlay_mic":
            self._mic_level = max(0.0, min(1.0, float(msg.get("level", 0.0))))
        elif kind == "overlay_target":
            tx = float(msg.get("x", self._x))
            ty = float(msg.get("y", self._y))
            is_click = bool(msg.get("click", False))
            dist = math.hypot(tx - self._x, ty - self._y)
            dur = min(max(dist / 900.0, 0.35), 0.95)
            self._flight = {
                "x0": self._x,
                "y0": self._y,
                "x1": tx,
                "y1": ty,
                "t0": now,
                "dur": dur,
                "click": is_click,
            }
            self._sync_visibility()
            self.queue_draw()
        elif kind == "overlay_draw":
            items = msg.get("items")
            self._draw_items = items if isinstance(items, list) else []
            self._sync_visibility()
            self.queue_draw()
        return False

    def _has_active_visual(self, now: float) -> bool:
        if self._draw_items:
            return True
        if not self._show_buddy:
            return False
        if self._follow_cursor:
            return True
        if self._state != "idle":
            return True
        if self._flight is not None or self._trail:
            return True
        if self._ripple is not None and (now - self._ripple[2]) < 0.65:
            return True
        if self._burst_t0 is not None and (now - self._burst_t0) < 0.7:
            return True
        return False

    def _sync_visibility(self) -> None:
        now = time.monotonic()
        want = self._has_active_visual(now)
        if want and not self.get_visible():
            self.show_all()
            self._make_click_through(self)
        elif not want and self.get_visible():
            self.hide()

    def _pointer_pos(self) -> tuple[float, float] | None:
        display = self.get_display()
        seat = display.get_default_seat()
        if seat is None:
            return None
        ptr = seat.get_pointer()
        if ptr is None:
            return None
        _scr, px, py = ptr.get_position()
        return float(px), float(py)

    def _tick(self) -> bool:
        now = time.monotonic()
        if not self._has_active_visual(now):
            if self.get_visible():
                self.hide()
            return True

        # Smooth mic level decay
        self._mic_smooth = self._mic_smooth * 0.65 + self._mic_level * 0.35

        # Update parabolic flight or cursor following
        if self._flight is not None:
            f = self._flight
            u = min(1.0, max(0.0, (now - f["t0"]) / max(0.05, f["dur"])))
            # Cubic ease-out
            e = 1.0 - (1.0 - u) ** 3
            dist = math.hypot(f["x1"] - f["x0"], f["y1"] - f["y0"])
            lift = min(dist * 0.22, 110.0)
            nx = f["x0"] + (f["x1"] - f["x0"]) * e
            ny = f["y0"] + (f["y1"] - f["y0"]) * e - math.sin(math.pi * e) * lift
            self._x, self._y = nx, ny
            self._trail.append((nx, ny, now))
            if u >= 1.0:
                if f["click"]:
                    self._ripple = (f["x1"], f["y1"], now)
                self._flight = None
        elif self._follow_cursor:
            pos = self._pointer_pos()
            if pos is not None:
                tx, ty = pos[0] + 24.0, pos[1] + 20.0
                self._x += (tx - self._x) * 0.24
                self._y += (ty - self._y) * 0.24

        # Trim trail & expire ripple/burst
        self._trail = [pt for pt in self._trail if (now - pt[2]) < 0.45][-18:]
        if self._ripple is not None and (now - self._ripple[2]) >= 0.65:
            self._ripple = None
        if self._burst_t0 is not None and (now - self._burst_t0) >= 0.7:
            self._burst_t0 = None

        if not self.get_visible():
            self.show_all()
            self._make_click_through(self)
        self.queue_draw()
        return True

    def _on_draw(self, _w: Gtk.Widget, cr: cairo.Context) -> bool:
        now = time.monotonic()
        t = now - self._t0

        # Clear to 100% transparent alpha
        cr.set_operator(cairo.OPERATOR_SOURCE)
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.0)
        cr.paint()
        cr.set_operator(cairo.OPERATOR_OVER)
        cr.set_antialias(cairo.ANTIALIAS_BEST)

        # 1. Guide mode on-screen drawings
        if self._draw_items:
            self._draw_guide_items(cr)

        # 2. Dotted Canopy flight trail
        if self._trail:
            for px, py, pt_t in self._trail:
                age = max(0.0, (now - pt_t) / 0.45)
                alpha = max(0.0, 0.72 * (1.0 - age))
                rad = max(1.2, 3.2 * (1.0 - age * 0.6))
                cr.new_path()
                cr.set_source_rgba(*hex_rgb(0xFF7246), alpha)
                cr.arc(px, py, rad, 0.0, 2.0 * math.pi)
                cr.fill()

        # 3. Click arrival ripple
        if self._ripple is not None:
            rx, ry, rt0 = self._ripple
            k = min(1.0, max(0.0, (now - rt0) / 0.6))
            rad = 8.0 + 24.0 * k
            alpha = max(0.0, 0.8 * (1.0 - k))
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0xFF7246), alpha)
            cr.set_line_width(2.2)
            cr.arc(rx, ry, rad, 0.0, 2.0 * math.pi)
            cr.stroke()
            # Center dot
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0xFF7246), alpha)
            cr.arc(rx, ry, 2.8, 0.0, 2.0 * math.pi)
            cr.fill()

        # 4. Drop Buddy + Status/Speech Pill (visible even when idle if follow_cursor is on, matching assets/freefall-app-states-dark.png)
        if self._show_buddy and (
            self._follow_cursor or self._state != "idle" or self._flight or self._ripple or self._burst_t0
        ):
            breath = math.sin(t * 2.0 * math.pi / 3.6)
            self._draw_buddy(cr, self._x, self._y, t, breath, now)
            if self._state != "idle" or self._pill_text:
                pill = self._pill_text or self._state.capitalize()
                self._draw_speech_pill(cr, self._x, self._y, pill, t)

        return False

    def _draw_buddy(self, cr: cairo.Context, tip_x: float, tip_y: float, t: float, breath: float, now: float) -> None:
        size = 30.0
        k = size / 28.0
        cx = tip_x + 13.0 * k
        cy = tip_y + 13.0 * k

        # Listening mic pulse rings
        if self._state == "listening":
            lv = self._mic_smooth
            r1 = (11.0 + lv * 12.0) * k
            r2 = (15.0 + lv * 18.0) * k
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0xFF7246), 0.6)
            cr.set_line_width(1.8)
            cr.arc(cx, cy, r1, 0.0, 2.0 * math.pi)
            cr.stroke()
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0xFF7246), 0.25)
            cr.set_line_width(1.3)
            cr.arc(cx, cy, r2, 0.0, 2.0 * math.pi)
            cr.stroke()

        # Done burst ring
        if self._burst_t0 is not None:
            bk = min(1.0, max(0.0, (now - self._burst_t0) / 0.6))
            cr.new_path()
            cr.set_source_rgba(*hex_rgb(0x38C98B), max(0.0, 0.6 * (1.0 - bk)))
            cr.set_line_width(2.2)
            cr.arc(cx, cy, (8.0 + 20.0 * bk) * k, 0.0, 2.0 * math.pi)
            cr.stroke()

        # Soft glow halo
        cr.new_path()
        glow_col = 0xFFBB2E if self._state == "paused" else (0xFF5577 if self._state == "error" else 0xFF7246)
        glow = cairo.RadialGradient(cx, cy, 2.0, cx, cy, 22.0 * k)
        glow.add_color_stop_rgba(0.0, *hex_rgb(glow_col), 0.42)
        glow.add_color_stop_rgba(1.0, *hex_rgb(glow_col), 0.0)
        cr.set_source(glow)
        cr.arc(cx, cy, 22.0 * k, 0.0, 2.0 * math.pi)
        cr.fill()

        # DropShape body
        cr.save()
        scale = 1.0 + 0.035 * breath
        cr.translate(cx, cy - 1.5 * breath)
        cr.scale(scale, scale)
        cr.translate(-16.0 * k, -16.0 * k)

        a0 = math.atan2(7.34 - 16.0, 18.43 - 16.0)
        a1 = math.atan2(18.43 - 16.0, 7.34 - 16.0)
        cr.new_path()
        cr.move_to(3.0 * k, 3.0 * k)
        cr.line_to(18.43 * k, 7.34 * k)
        cr.arc(16.0 * k, 16.0 * k, 9.0 * k, a0, a1)
        cr.close_path()

        grad = cairo.LinearGradient(3.0 * k, 3.0 * k, 25.0 * k, 25.0 * k)
        if self._state == "paused":
            grad.add_color_stop_rgb(0.0, *hex_rgb(0xFFD060))
            grad.add_color_stop_rgb(1.0, *hex_rgb(0xE8A010))
        elif self._state == "error":
            grad.add_color_stop_rgb(0.0, *hex_rgb(0xFF7A94))
            grad.add_color_stop_rgb(1.0, *hex_rgb(0xE3365A))
        else:
            grad.add_color_stop_rgb(0.0, *hex_rgb(0xFF9C73))
            grad.add_color_stop_rgb(0.5, *hex_rgb(0xFF7246))
            grad.add_color_stop_rgb(1.0, *hex_rgb(0xF0582B))
        cr.set_source(grad)
        cr.fill_preserve()

        # White rim
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.95)
        cr.set_line_width(1.8)
        cr.stroke()

        # Specular highlight
        cr.save()
        cr.translate(12.5 * k, 12.5 * k)
        cr.rotate(-math.pi / 4.0)
        cr.scale(4.2 * k, 2.7 * k)
        cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * math.pi)
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.35)
        cr.fill()
        cr.restore()

        # State inner glyph
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.96)
        if self._state == "paused":
            cr.rectangle(13.0 * k, 12.5 * k, 2.2 * k, 7.0 * k)
            cr.rectangle(16.8 * k, 12.5 * k, 2.2 * k, 7.0 * k)
            cr.fill()
        elif self._state == "done":
            cr.set_line_width(2.0)
            cr.set_line_cap(cairo.LINE_CAP_ROUND)
            cr.set_line_join(cairo.LINE_JOIN_ROUND)
            cr.move_to(12.4 * k, 16.0 * k)
            cr.line_to(15.0 * k, 18.6 * k)
            cr.line_to(19.6 * k, 13.4 * k)
            cr.stroke()
        elif self._state == "error":
            cr.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
            cr.set_font_size(11.0 * k)
            cr.move_to(14.0 * k, 19.6 * k)
            cr.show_text("!")
        cr.restore()

    def _draw_speech_pill(self, cr: cairo.Context, tip_x: float, tip_y: float, text: str, t: float) -> None:
        cr.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
        cr.set_font_size(12.5)
        clipped = text if len(text) <= 44 else text[:43] + "…"
        ext = cr.text_extents(clipped)
        wave_w = 24.0 if self._state == "listening" else 14.0
        pad_x = 12.0
        pill_w = pad_x * 2 + wave_w + ext.width + 6.0
        pill_h = 32.0

        # Place right of buddy, flipping left near screen right edge
        px = tip_x + 36.0
        if px + pill_w > self._width - 16:
            px = max(12.0, tip_x - pill_w - 14.0)
        py = max(12.0, min(self._height - pill_h - 12.0, tip_y + 2.0))

        # Soft drop shadow
        _rounded_rect(cr, px, py + 3.0, pill_w, pill_h, 16.0)
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.35)
        cr.fill()

        # Dark frosted surface (#1D1F26)
        _rounded_rect(cr, px, py, pill_w, pill_h, 16.0)
        cr.set_source_rgba(*hex_rgb(0x1D1F26), 0.94)
        cr.fill_preserve()
        border_col = 0xFF7246 if self._state == "listening" else 0xFFFFFF
        border_alpha = 0.72 if self._state == "listening" else 0.16
        cr.set_source_rgba(*hex_rgb(border_col), border_alpha)
        cr.set_line_width(1.2)
        cr.stroke()

        # Left indicator: animated waveform bars when listening, or Canopy dot
        ix = px + pad_x
        mid_y = py + pill_h / 2.0
        if self._state == "listening":
            for i in range(5):
                amp = 3.5 + (6.5 + self._mic_smooth * 7.0) * abs(math.sin(t * 7.0 + i * 1.1))
                cr.set_source_rgb(*hex_rgb(0xFF7246))
                _rounded_rect(cr, ix + i * 4.2, mid_y - amp / 2.0, 2.4, amp, 1.2)
                cr.fill()
        else:
            cr.set_source_rgb(*hex_rgb(0xFF7246))
            cr.arc(ix + 4.0, mid_y, 3.6, 0.0, 2.0 * math.pi)
            cr.fill()

        # Crisp white text
        cr.set_source_rgba(*hex_rgb(0xF3F4F7), 0.98)
        cr.move_to(px + pad_x + wave_w + 2.0, mid_y + 4.5)
        cr.show_text(clipped)

    def _draw_guide_items(self, cr: cairo.Context) -> None:
        cr.select_font_face("Sans", cairo.FONT_SLANT_NORMAL, cairo.FONT_WEIGHT_BOLD)
        for item in self._draw_items:
            kind = item.get("kind")
            col = item.get("color") or [255, 114, 70]
            r, g, b = col[0] / 255.0, col[1] / 255.0, col[2] / 255.0
            lw = max(2.0, float(item.get("width", 3)))

            if kind == "box":
                x, y, w, h = float(item["x"]), float(item["y"]), float(item["w"]), float(item["h"])
                _rounded_rect(cr, x, y, w, h, 8.0)
                if item.get("fill"):
                    cr.set_source_rgba(r, g, b, 0.16)
                    cr.fill_preserve()
                cr.set_source_rgba(r, g, b, 0.95)
                cr.set_line_width(lw)
                cr.stroke()
                if item.get("label"):
                    self._draw_tag(cr, x, max(8.0, y - 26.0), str(item["label"]), (r, g, b))

            elif kind == "circle":
                cx, cy, rad = float(item["cx"]), float(item["cy"]), float(item["r"])
                cr.new_path()
                cr.arc(cx, cy, rad, 0.0, 2.0 * math.pi)
                cr.set_source_rgba(r, g, b, 0.12)
                cr.fill_preserve()
                cr.set_source_rgba(r, g, b, 0.95)
                cr.set_line_width(lw)
                cr.stroke()
                if item.get("label"):
                    self._draw_tag(cr, cx - rad, max(8.0, cy - rad - 26.0), str(item["label"]), (r, g, b))

            elif kind == "ellipse":
                x, y, w, h = float(item["x"]), float(item["y"]), float(item["w"]), float(item["h"])
                cr.save()
                cr.new_path()
                cr.translate(x + w / 2.0, y + h / 2.0)
                cr.scale(max(1.0, w / 2.0), max(1.0, h / 2.0))
                cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * math.pi)
                cr.restore()
                cr.set_source_rgba(r, g, b, 0.95)
                cr.set_line_width(lw)
                cr.stroke()

            elif kind in ("line", "arrow"):
                x1, y1, x2, y2 = float(item["x1"]), float(item["y1"]), float(item["x2"]), float(item["y2"])
                cr.set_source_rgba(r, g, b, 0.95)
                cr.set_line_width(lw)
                cr.set_line_cap(cairo.LINE_CAP_ROUND)
                cr.move_to(x1, y1)
                cr.line_to(x2, y2)
                cr.stroke()
                if kind == "arrow":
                    ang = math.atan2(y2 - y1, x2 - x1)
                    hl = 13.0
                    cr.move_to(x2, y2)
                    cr.line_to(x2 - hl * math.cos(ang - 0.45), y2 - hl * math.sin(ang - 0.45))
                    cr.line_to(x2 - hl * math.cos(ang + 0.45), y2 - hl * math.sin(ang + 0.45))
                    cr.close_path()
                    cr.fill()
                if item.get("label"):
                    self._draw_tag(cr, (x1 + x2) / 2.0, (y1 + y2) / 2.0 - 24.0, str(item["label"]), (r, g, b))

            elif kind == "stroke":
                pts = item.get("points") or []
                if len(pts) >= 2:
                    marker = bool(item.get("marker"))
                    cr.set_source_rgba(r, g, b, 0.35 if marker else 0.95)
                    cr.set_line_width(14.0 if marker else lw)
                    cr.set_line_cap(cairo.LINE_CAP_ROUND)
                    cr.set_line_join(cairo.LINE_JOIN_ROUND)
                    cr.move_to(float(pts[0][0]), float(pts[0][1]))
                    for p in pts[1:]:
                        cr.line_to(float(p[0]), float(p[1]))
                    cr.stroke()

            elif kind == "step":
                sx, sy, n = float(item["x"]), float(item["y"]), int(item["n"])
                cr.new_path()
                cr.arc(sx, sy, 13.0, 0.0, 2.0 * math.pi)
                cr.set_source_rgba(r, g, b, 0.98)
                cr.fill_preserve()
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.95)
                cr.set_line_width(1.6)
                cr.stroke()
                cr.set_font_size(12.0)
                num = str(n)
                ext = cr.text_extents(num)
                cr.set_source_rgb(1.0, 1.0, 1.0)
                cr.move_to(sx - ext.width / 2.0 - ext.x_bearing, sy + ext.height / 2.0)
                cr.show_text(num)
                if item.get("label"):
                    self._draw_tag(cr, sx + 18.0, sy - 11.0, str(item["label"]), (r, g, b))

            elif kind == "label":
                self._draw_tag(cr, float(item["x"]), float(item["y"]), str(item.get("text", "")), (r, g, b))

            elif kind == "card":
                cx, cy = float(item["x"]), float(item["y"])
                lines = str(item.get("text", "")).splitlines()[:16] or [""]
                cr.set_font_size(12.5)
                max_w = max(cr.text_extents(ln[:64]).width for ln in lines)
                cw = min(440.0, max(180.0, max_w + 28.0))
                ch = len(lines) * 18.0 + 24.0
                _rounded_rect(cr, cx, cy, cw, ch, 12.0)
                cr.set_source_rgba(*hex_rgb(0x1D1F26), 0.95)
                cr.fill_preserve()
                cr.set_source_rgba(r, g, b, 0.85)
                cr.set_line_width(1.5)
                cr.stroke()
                cr.set_source_rgb(*hex_rgb(0xF3F4F7))
                for idx, ln in enumerate(lines):
                    cr.move_to(cx + 14.0, cy + 24.0 + idx * 18.0)
                    cr.show_text(ln[:64])

    def _draw_tag(self, cr: cairo.Context, x: float, y: float, text: str, rgb: tuple[float, float, float]) -> None:
        cr.set_font_size(12.0)
        clipped = text[:56]
        ext = cr.text_extents(clipped)
        w = ext.width + 16.0
        h = 22.0
        _rounded_rect(cr, x, y, w, h, 7.0)
        cr.set_source_rgba(*hex_rgb(0x1D1F26), 0.94)
        cr.fill_preserve()
        cr.set_source_rgba(rgb[0], rgb[1], rgb[2], 0.9)
        cr.set_line_width(1.2)
        cr.stroke()
        cr.set_source_rgb(*hex_rgb(0xF3F4F7))
        cr.move_to(x + 8.0, y + 15.5)
        cr.show_text(clipped)


class SettingsWindow(Gtk.Window):
    """7-pane Settings window (700 x 520) matching macOS SettingsView.swift:
    General, Voice, Models, Safety, Shortcuts, Privacy, About."""

    PANES = [
        ("general", "General"),
        ("voice", "Voice"),
        ("models", "Models"),
        ("safety", "Safety"),
        ("shortcuts", "Shortcuts"),
        ("privacy", "Privacy"),
        ("about", "About"),
    ]

    def __init__(self) -> None:
        super().__init__(title="Freefall Settings")
        self.set_default_size(700, 520)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.connect("delete-event", lambda _w, _e: (self.hide(), True)[1])

        self._updating = False
        self._presets: list[tuple[str, str]] = []
        self._stt_presets: list[tuple[str, str]] = []
        self._voice_presets: list[tuple[str, str]] = []
        self._display_choices: list[tuple[int, str]] = []
        self._state: dict = {}
        self._nav_buttons: dict[str, Gtk.Button] = {}
        self._active_pane = "general"

        outer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.add(outer)

        # Left sidebar (170px)
        sidebar = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
        sidebar.set_size_request(170, -1)
        sidebar.get_style_context().add_class("ff-sidebar")
        sidebar.set_border_width(10)
        outer.pack_start(sidebar, False, False, 0)

        sb_hdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        sb_hdr.set_margin_bottom(10)
        sb_hdr.set_margin_start(4)
        sb_hdr.pack_start(DropMark(18), False, False, 0)
        sb_lbl = Gtk.Label(label="Settings")
        sb_lbl.get_style_context().add_class("ff-headline")
        sb_hdr.pack_start(sb_lbl, False, False, 0)
        sidebar.pack_start(sb_hdr, False, False, 0)

        for key, label in self.PANES:
            btn = Gtk.Button(label=label)
            btn.set_alignment(0.0, 0.5)
            btn.get_style_context().add_class("ff-nav-btn")
            btn.connect("clicked", lambda _b, k=key: self.select_pane(k))
            set_pointer_cursor(btn)
            sidebar.pack_start(btn, False, False, 0)
            self._nav_buttons[key] = btn

        # Right column: pane title + scrollable stack + bottom Save bar
        right = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        outer.pack_start(right, True, True, 0)

        self.pane_title = Gtk.Label(label="General")
        self.pane_title.set_xalign(0.0)
        self.pane_title.set_margin_start(20)
        self.pane_title.set_margin_top(14)
        self.pane_title.set_margin_bottom(10)
        self.pane_title.get_style_context().add_class("ff-title")
        right.pack_start(self.pane_title, False, False, 0)

        div_t = Gtk.Box()
        div_t.get_style_context().add_class("ff-hairline")
        right.pack_start(div_t, False, False, 0)

        self.stack = Gtk.Stack()
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(100)
        self.stack.add_named(self._pane_general(), "general")
        self.stack.add_named(self._pane_voice(), "voice")
        self.stack.add_named(self._pane_models(), "models")
        self.stack.add_named(self._pane_safety(), "safety")
        self.stack.add_named(self._pane_shortcuts(), "shortcuts")
        self.stack.add_named(self._pane_privacy(), "privacy")
        self.stack.add_named(self._pane_about(), "about")
        right.pack_start(self.stack, True, True, 0)

        div_b = Gtk.Box()
        div_b.get_style_context().add_class("ff-hairline")
        right.pack_start(div_b, False, False, 0)

        foot = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        foot.set_margin_start(20)
        foot.set_margin_end(20)
        foot.set_margin_top(10)
        foot.set_margin_bottom(10)
        self.status_note = Gtk.Label(label="")
        self.status_note.set_xalign(0.0)
        self.status_note.set_ellipsize(Pango.EllipsizeMode.END)
        self.status_note.get_style_context().add_class("ff-callout")
        foot.pack_start(self.status_note, True, True, 0)

        save_btn = Gtk.Button(label="Save & Restart Brain")
        save_btn.get_style_context().add_class("ff-primary-btn")
        save_btn.connect("clicked", self._on_save)
        set_pointer_cursor(save_btn)
        foot.pack_end(save_btn, False, False, 0)
        right.pack_end(foot, False, False, 0)

        self.select_pane("general")

    def select_pane(self, key: str) -> None:
        self._active_pane = key
        self.stack.set_visible_child_name(key)
        for k, label in self.PANES:
            if k == key:
                self.pane_title.set_text(label)
            ctx = self._nav_buttons[k].get_style_context()
            if k == key:
                ctx.add_class("ff-nav-btn-active")
            else:
                ctx.remove_class("ff-nav-btn-active")

    def _scroll_form(self) -> tuple[Gtk.ScrolledWindow, Gtk.Box]:
        sc = Gtk.ScrolledWindow()
        sc.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        box.set_margin_start(20)
        box.set_margin_end(20)
        box.set_margin_top(14)
        box.set_margin_bottom(16)
        sc.add(box)
        return sc, box

    def _section(self, parent: Gtk.Box, title: str) -> Gtk.Box:
        hdr = Gtk.Label(label=title.upper())
        hdr.set_xalign(0.0)
        hdr.get_style_context().add_class("ff-section-hdr")
        parent.pack_start(hdr, False, False, 0)
        card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        card.get_style_context().add_class("ff-card")
        parent.pack_start(card, False, False, 0)
        return card

    def _toggle_row(self, parent: Gtk.Box, title: str, subtitle: str) -> Gtk.Switch:
        row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        l1 = Gtk.Label(label=title)
        l1.set_xalign(0.0)
        l1.get_style_context().add_class("ff-label")
        l2 = Gtk.Label(label=subtitle)
        l2.set_xalign(0.0)
        l2.set_line_wrap(True)
        l2.get_style_context().add_class("ff-caption")
        col.pack_start(l1, False, False, 0)
        col.pack_start(l2, False, False, 0)
        row.pack_start(col, True, True, 0)
        sw = Gtk.Switch()
        sw.set_valign(Gtk.Align.CENTER)
        set_pointer_cursor(sw)
        row.pack_end(sw, False, False, 0)
        parent.pack_start(row, False, False, 0)
        return sw

    def _pane_general(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        beh = self._section(box, "Companion & Behaviour")
        self.sw_buddy = self._toggle_row(
            beh,
            "Show floating Drop buddy",
            "Displays the Canopy orange Drop companion on your transparent desktop overlay.",
        )
        self.sw_follow = self._toggle_row(
            beh,
            "Follow my cursor",
            "Keeps the Drop companion gently tracking your pointer while listening or acting.",
        )
        dr = self._section(box, "Drawing on screen")
        self.sw_draw = self._toggle_row(
            dr,
            "Let Freefall draw on my screen",
            "Boxes, circles, arrows, numbered steps and answer cards in Guide mode. Esc clears them.",
        )
        vs = self._section(box, "Reply voice")
        gv_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.gen_voice_combo = Gtk.ComboBoxText()
        self.gen_voice_combo.connect("changed", self._on_voice_combo_changed)
        gv_row.pack_start(self.gen_voice_combo, True, True, 0)
        gv_test = Gtk.Button(label="Test voice")
        gv_test.get_style_context().add_class("ff-secondary-btn")
        gv_test.connect("clicked", self._on_test_speak)
        set_pointer_cursor(gv_test)
        gv_row.pack_end(gv_test, False, False, 0)
        vs.pack_start(gv_row, False, False, 0)
        gv_hint = Gtk.Label(label="Changes take effect immediately. Open Voice in the sidebar for speech rate & STT.")
        gv_hint.set_xalign(0.0)
        gv_hint.set_line_wrap(True)
        gv_hint.get_style_context().add_class("ff-caption")
        vs.pack_start(gv_hint, False, False, 0)
        ds = self._section(box, "Capture screen")
        self.display_combo = Gtk.ComboBoxText()
        self.display_combo.connect("changed", self._on_display_combo_changed)
        ds.pack_start(self.display_combo, False, False, 0)
        ds_hint = Gtk.Label(
            label="Pick All displays to see and control apps across dual monitors, or focus on one monitor for higher resolution."
        )
        ds_hint.set_xalign(0.0)
        ds_hint.set_line_wrap(True)
        ds_hint.get_style_context().add_class("ff-caption")
        ds.pack_start(ds_hint, False, False, 0)
        br = self._section(box, "Brain connection")
        row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.gen_dot = DotIndicator(8, 0x38C98B)
        self.gen_status = Gtk.Label(label="Connected to local brain")
        self.gen_status.set_xalign(0.0)
        self.gen_status.get_style_context().add_class("ff-body")
        retry = Gtk.Button(label="Reconnect")
        retry.get_style_context().add_class("ff-secondary-btn")
        retry.connect("clicked", lambda _b: send_event({"type": "retry_connect"}))
        set_pointer_cursor(retry)
        row.pack_start(self.gen_dot, False, False, 0)
        row.pack_start(self.gen_status, True, True, 0)
        row.pack_end(retry, False, False, 0)
        br.pack_start(row, False, False, 0)
        return sc

    def _pane_voice(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        # Spoken replies & Reply voice at the top so it is immediately visible
        sp_sec = self._section(box, "Spoken replies & voice")
        v_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        vl = Gtk.Label(label="Reply voice")
        vl.get_style_context().add_class("ff-label")
        v_row.pack_start(vl, False, False, 0)
        self.voice_combo = Gtk.ComboBoxText()
        self.voice_combo.connect("changed", self._on_voice_combo_changed)
        v_row.pack_end(self.voice_combo, True, True, 0)
        sp_sec.pack_start(v_row, False, False, 0)
        rate_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        rl = Gtk.Label(label="Speech rate")
        rl.get_style_context().add_class("ff-label")
        rate_row.pack_start(rl, False, False, 0)
        self.rate_scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, 0, 100, 5)
        self.rate_scale.set_draw_value(False)
        self.rate_scale.set_size_request(180, -1)
        rate_row.pack_start(self.rate_scale, True, True, 0)
        test_btn = Gtk.Button(label="Play test reply")
        test_btn.get_style_context().add_class("ff-secondary-btn")
        test_btn.connect("clicked", self._on_test_speak)
        set_pointer_cursor(test_btn)
        rate_row.pack_end(test_btn, False, False, 0)
        sp_sec.pack_start(rate_row, False, False, 0)
        self.sw_speak_on_voice = self._toggle_row(
            sp_sec,
            "Speak back when I instruct using voice",
            "Automatically reads back what Freefall did after push-to-talk, Live, or mic requests.",
        )
        self.sw_speak = self._toggle_row(
            sp_sec,
            "Always speak replies aloud (typed & external agents)",
            "Reads Freefall answers and completion summaries locally using Kokoro neural TTS (falls back to system voice). Esc or Talk stops immediately.",
        )

        stt_sec = self._section(box, "Speech to text")
        l1 = Gtk.Label(label="Active speech-to-text backend")
        l1.set_xalign(0.0)
        l1.get_style_context().add_class("ff-caption")
        stt_sec.pack_start(l1, False, False, 0)
        self.stt_combo = Gtk.ComboBoxText()
        stt_sec.pack_start(self.stt_combo, False, False, 0)

        lang_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        ll = Gtk.Label(label="Spoken language")
        ll.set_xalign(0.0)
        ll.get_style_context().add_class("ff-label")
        lang_row.pack_start(ll, True, True, 0)
        self.lang_combo = Gtk.ComboBoxText()
        self._langs = [
            ("Auto-detect", "auto"),
            ("English", "en"),
            ("Spanish", "es"),
            ("French", "fr"),
            ("German", "de"),
            ("Arabic", "ar"),
            ("Chinese", "zh"),
            ("Japanese", "ja"),
        ]
        for lbl, _c in self._langs:
            self.lang_combo.append_text(lbl)
        self.lang_combo.set_active(0)
        lang_row.pack_end(self.lang_combo, False, False, 0)
        stt_sec.pack_start(lang_row, False, False, 0)

        # On-device Speech Model Manager (mirrors SpeechModel.swift)
        sm_sec = self._section(box, "On-device speech models")
        sm_top = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        sm_hint = Gtk.Label(label="Downloaded models run 100% locally on your machine.")
        sm_hint.set_xalign(0.0)
        sm_hint.get_style_context().add_class("ff-caption")
        sm_top.pack_start(sm_hint, True, True, 0)
        ref_btn = Gtk.Button(label="Refresh")
        ref_btn.get_style_context().add_class("ff-secondary-btn")
        ref_btn.connect("clicked", lambda _b: send_event({"type": "speech_model_action", "action": "refresh", "model": ""}))
        set_pointer_cursor(ref_btn)
        sm_top.pack_end(ref_btn, False, False, 0)
        sm_sec.pack_start(sm_top, False, False, 0)
        self.speech_models_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        sm_sec.pack_start(self.speech_models_box, False, False, 0)
        return sc

    def _pane_models(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        m_sec = self._section(box, "Planner model")
        self.model_combo = Gtk.ComboBoxText()
        self.model_combo.connect("changed", self._on_model_combo)
        m_sec.pack_start(self.model_combo, False, False, 0)
        self.model_entry = Gtk.Entry()
        self.model_entry.set_placeholder_text("vendor:model (e.g. openai-compatible:gh/claude-haiku-5.5)")
        self.model_entry.get_style_context().add_class("ff-input")
        m_sec.pack_start(self.model_entry, False, False, 0)

        u_lbl = Gtk.Label(label="OpenAI-compatible Base URL (OmniRoute / vLLM / LM Studio)")
        u_lbl.set_xalign(0.0)
        u_lbl.get_style_context().add_class("ff-caption")
        m_sec.pack_start(u_lbl, False, False, 0)
        self.base_url_entry = Gtk.Entry()
        self.base_url_entry.set_placeholder_text("http://127.0.0.1:20128/v1")
        self.base_url_entry.get_style_context().add_class("ff-input")
        m_sec.pack_start(self.base_url_entry, False, False, 0)

        k_sec = self._section(box, "API keys (Secret Service keyring, never written to disk)")
        self._key_slots = [
            ("OPENAI_API_KEY", "openai"),
            ("ANTHROPIC_API_KEY", "anthropic"),
            ("GEMINI_API_KEY", "gemini"),
            ("OPENROUTER_API_KEY", "openrouter"),
            ("OPENAI_COMPATIBLE_API_KEY", "openai-compatible"),
        ]
        self.key_slot_combo = Gtk.ComboBoxText()
        for env_name, _v in self._key_slots:
            self.key_slot_combo.append_text(env_name)
        self.key_slot_combo.set_active(0)
        k_sec.pack_start(self.key_slot_combo, False, False, 0)

        self.api_key_entry = Gtk.Entry()
        self.api_key_entry.set_visibility(False)
        self.api_key_entry.set_placeholder_text("Paste API key and click Save & Restart Brain")
        self.api_key_entry.get_style_context().add_class("ff-input")
        k_sec.pack_start(self.api_key_entry, False, False, 0)
        return sc

    def _pane_safety(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        sec = self._section(box, "Safety & Confirmation")
        self.sw_confirm = self._toggle_row(
            sec,
            "Ask before sending, deleting, paying or entering a password",
            "Confirmations default to deny when timed out or cancelled.",
        )
        cd_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        cd_lbl = Gtk.Label(label="Confirmation countdown (seconds)")
        cd_lbl.set_xalign(0.0)
        cd_lbl.get_style_context().add_class("ff-label")
        cd_row.pack_start(cd_lbl, True, True, 0)
        self.countdown_spin = Gtk.SpinButton.new_with_range(5, 60, 5)
        cd_row.pack_end(self.countdown_spin, False, False, 0)
        sec.pack_start(cd_row, False, False, 0)

        self.sw_drive = self._toggle_row(
            sec,
            "Allow Drive mode (Mouse & Keyboard control)",
            "Lets Freefall move your pointer, click, and type via XTest/Portal. Moving your mouse pauses; Esc twice stops.",
        )

        tol_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        tol_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        tol_lbl = Gtk.Label(label="Pointer tolerance")
        tol_lbl.set_xalign(0.0)
        tol_lbl.get_style_context().add_class("ff-label")
        tol_sub = Gtk.Label(label="Assistive ignores gentle drift from head pointers or gamepads; clicks and keys still stop.")
        tol_sub.set_xalign(0.0)
        tol_sub.set_line_wrap(True)
        tol_sub.get_style_context().add_class("ff-caption")
        tol_box.pack_start(tol_lbl, False, False, 0)
        tol_box.pack_start(tol_sub, False, False, 0)
        tol_row.pack_start(tol_box, True, True, 0)
        self.tol_combo = Gtk.ComboBoxText()
        self._tolerances = [("Standard", "standard"), ("Assistive", "assistive")]
        for lbl, _code in self._tolerances:
            self.tol_combo.append_text(lbl)
        self.tol_combo.set_active(0)
        tol_row.pack_end(self.tol_combo, False, False, 0)
        sec.pack_start(tol_row, False, False, 0)

        stop_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        sl = Gtk.Label(label="Emergency stop")
        sl.set_xalign(0.0)
        sl.get_style_context().add_class("ff-label")
        kc = Gtk.Label(label="Esc Esc (always on)")
        kc.get_style_context().add_class("ff-keycap")
        stop_row.pack_start(sl, True, True, 0)
        stop_row.pack_end(kc, False, False, 0)
        sec.pack_start(stop_row, False, False, 0)
        return sc

    def _pane_shortcuts(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        sec = self._section(box, "Global Shortcuts")
        ptt_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        ptt_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        ptt_lbl = Gtk.Label(label="Push to talk (hold from any app)")
        ptt_lbl.set_xalign(0.0)
        ptt_lbl.get_style_context().add_class("ff-body")
        ptt_sub = Gtk.Label(label="Rebinds live on X11 when saved. On Wayland, configure via desktop GlobalShortcuts.")
        ptt_sub.set_xalign(0.0)
        ptt_sub.set_line_wrap(True)
        ptt_sub.get_style_context().add_class("ff-caption")
        ptt_box.pack_start(ptt_lbl, False, False, 0)
        ptt_box.pack_start(ptt_sub, False, False, 0)
        ptt_row.pack_start(ptt_box, True, True, 0)
        self.ptt_combo = Gtk.ComboBoxText()
        self._ptt_choices = [
            "Ctrl+Space",
            "Alt+Space",
            "Super+Space",
            "Ctrl+Shift+Space",
            "Right Ctrl",
            "Right Alt",
            "F8",
            "F9",
            "F10",
            "F12",
        ]
        for choice in self._ptt_choices:
            self.ptt_combo.append_text(choice)
        self.ptt_combo.set_active(0)
        ptt_row.pack_end(self.ptt_combo, False, False, 0)
        sec.pack_start(ptt_row, False, False, 0)

        for title, cap in (
            ("Stop everything", "Esc Esc"),
            ("Confirm / cancel action", "Return / Esc"),
            ("Clear Guide drawings", "Esc"),
        ):
            r = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
            tl = Gtk.Label(label=title)
            tl.set_xalign(0.0)
            tl.get_style_context().add_class("ff-body")
            kl = Gtk.Label(label=cap)
            kl.get_style_context().add_class("ff-keycap")
            r.pack_start(tl, True, True, 0)
            r.pack_end(kl, False, False, 0)
            sec.pack_start(r, False, False, 0)
        return sc

    def _pane_privacy(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        p_sec = self._section(box, "Private mode (share one app only)")
        p_hint = Gtk.Label(label="Leave blank to share the whole screen, or pick a running app:")
        p_hint.set_xalign(0.0)
        p_hint.get_style_context().add_class("ff-caption")
        p_sec.pack_start(p_hint, False, False, 0)
        self.app_picker_combo = Gtk.ComboBoxText()
        self.app_picker_combo.connect("changed", self._on_app_picked)
        p_sec.pack_start(self.app_picker_combo, False, False, 0)
        self.priv_entry = Gtk.Entry()
        self.priv_entry.set_placeholder_text("Target app name (optional)")
        self.priv_entry.get_style_context().add_class("ff-input")
        p_sec.pack_start(self.priv_entry, False, False, 0)

        mem_sec = self._section(box, "Local Memory (~/.freefall/memory.json)")
        self.sw_memory = self._toggle_row(
            mem_sec,
            "Remember my recent tasks and preferences",
            "Stored only on this computer. Sends a brief summary to the planner when enabled.",
        )
        self.mem_summary_lbl = Gtk.Label(label="Nothing remembered yet.")
        self.mem_summary_lbl.set_xalign(0.0)
        self.mem_summary_lbl.set_line_wrap(True)
        self.mem_summary_lbl.get_style_context().add_class("ff-caption")
        mem_sec.pack_start(self.mem_summary_lbl, False, False, 0)

        pref_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.pref_entry = Gtk.Entry()
        self.pref_entry.set_placeholder_text("Add preference (e.g. Sign emails as Abdul)")
        self.pref_entry.get_style_context().add_class("ff-input")
        pref_row.pack_start(self.pref_entry, True, True, 0)
        add_pref = Gtk.Button(label="Add")
        add_pref.get_style_context().add_class("ff-secondary-btn")
        add_pref.connect("clicked", self._on_add_pref)
        set_pointer_cursor(add_pref)
        pref_row.pack_start(add_pref, False, False, 0)
        clr_mem = Gtk.Button(label="Clear")
        clr_mem.get_style_context().add_class("ff-secondary-btn")
        clr_mem.connect("clicked", lambda _b: send_event({"type": "clear_memory"}))
        set_pointer_cursor(clr_mem)
        pref_row.pack_end(clr_mem, False, False, 0)
        mem_sec.pack_start(pref_row, False, False, 0)

        notes_sec = self._section(box, "Notes for one app")
        self.notes_list_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        notes_sec.pack_start(self.notes_list_box, False, False, 0)
        n_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.note_app_entry = Gtk.Entry()
        self.note_app_entry.set_placeholder_text("App (e.g. Firefox)")
        self.note_app_entry.set_size_request(130, -1)
        self.note_app_entry.get_style_context().add_class("ff-input")
        self.note_text_entry = Gtk.Entry()
        self.note_text_entry.set_placeholder_text("One-line instruction for this app")
        self.note_text_entry.get_style_context().add_class("ff-input")
        add_note = Gtk.Button(label="Add note")
        add_note.get_style_context().add_class("ff-secondary-btn")
        add_note.connect("clicked", self._on_add_app_note)
        set_pointer_cursor(add_note)
        n_row.pack_start(self.note_app_entry, False, False, 0)
        n_row.pack_start(self.note_text_entry, True, True, 0)
        n_row.pack_end(add_note, False, False, 0)
        notes_sec.pack_start(n_row, False, False, 0)
        return sc

    def _pane_about(self) -> Gtk.Widget:
        sc, box = self._scroll_form()
        sec = self._section(box, "Freefall for Linux")
        row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=12)
        row.pack_start(DropMark(36), False, False, 0)
        col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
        t1 = Gtk.Label(label="Freefall 0.3.0 — Linux Edition")
        t1.set_xalign(0.0)
        t1.get_style_context().add_class("ff-title")
        t2 = Gtk.Label(label="Open source, model-agnostic voice & screen agent for Linux.")
        t2.set_xalign(0.0)
        t2.set_line_wrap(True)
        t2.get_style_context().add_class("ff-callout")
        col.pack_start(t1, False, False, 0)
        col.pack_start(t2, False, False, 0)
        row.pack_start(col, True, True, 0)
        sec.pack_start(row, False, False, 0)

        # Author & Linux Edition credits
        auth_sec = self._section(box, "Author & Linux Edition")
        ahdr = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        aname = Gtk.Label(label="Dr. Abdul Hamid")
        aname.set_xalign(0.0)
        aname.get_style_context().add_class("ff-title")
        ahdr.pack_start(aname, False, False, 0)
        abadge = Gtk.Label(label="Linux Lead & Author")
        abadge.get_style_context().add_class("ff-badge-ready")
        abadge.set_valign(Gtk.Align.CENTER)
        ahdr.pack_start(abadge, False, False, 0)
        auth_sec.pack_start(ahdr, False, False, 0)

        abio = Gtk.Label(
            label=(
                "Creator and maintainer of the Freefall Linux Edition — taking Freefall from a "
                "command-line preview to a full native Linux voice, dual-screen, and multi-agent platform."
            )
        )
        abio.set_xalign(0.0)
        abio.set_line_wrap(True)
        abio.get_style_context().add_class("ff-body")
        auth_sec.pack_start(abio, False, False, 0)

        highlights = (
            "• Native GTK3 desktop UI, transparent Cairo Drop Buddy & Guide overlay, and dual-monitor capture",
            "• Hands-free local Live voice (on-device Whisper/Parakeet + VAD) and offline Kokoro neural TTS",
            "• Universal agent control via MCP, HTTP REST/OpenAPI & CLI (Cursor, Antigravity, Hermes, Grok)",
            "• Caller audit trail (Who's using), hands-off auto-resume, and browser tab-close safety",
        )
        hl_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        hl_box.set_margin_top(2)
        for item in highlights:
            hl = Gtk.Label(label=item)
            hl.set_xalign(0.0)
            hl.set_line_wrap(True)
            hl.get_style_context().add_class("ff-caption")
            hl_box.pack_start(hl, False, False, 0)
        auth_sec.pack_start(hl_box, False, False, 0)

        links_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        links_row.set_margin_top(4)
        gh_btn = Gtk.Button(label="GitHub: appscluster/freefall")
        gh_btn.get_style_context().add_class("ff-secondary-btn")
        gh_btn.connect("clicked", lambda _b: self._open_url("https://github.com/appscluster/freefall"))
        set_pointer_cursor(gh_btn)
        links_row.pack_start(gh_btn, False, False, 0)

        li_btn = Gtk.Button(label="LinkedIn: /in/ahceo")
        li_btn.get_style_context().add_class("ff-secondary-btn")
        li_btn.connect("clicked", lambda _b: self._open_url("https://www.linkedin.com/in/ahceo"))
        set_pointer_cursor(li_btn)
        links_row.pack_start(li_btn, False, False, 0)

        self.author_note = Gtk.Label(label="")
        self.author_note.get_style_context().add_class("ff-caption")
        links_row.pack_start(self.author_note, False, False, 0)
        auth_sec.pack_start(links_row, False, False, 0)

        diag_sec = self._section(box, "Diagnostics")
        d_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        copy_diag = Gtk.Button(label="Copy diagnostic report")
        copy_diag.get_style_context().add_class("ff-secondary-btn")
        copy_diag.connect("clicked", self._on_copy_diag)
        set_pointer_cursor(copy_diag)
        self.diag_note = Gtk.Label(label="")
        self.diag_note.get_style_context().add_class("ff-caption")
        d_row.pack_start(copy_diag, False, False, 0)
        d_row.pack_start(self.diag_note, False, False, 0)
        diag_sec.pack_start(d_row, False, False, 0)
        return sc

    def _open_url(self, url: str) -> None:
        try:
            Gtk.show_uri_on_window(self, url, Gtk.get_current_event_time() or Gdk.CURRENT_TIME)
            self.author_note.set_text("Opened in browser")
        except Exception:
            cb = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
            cb.set_text(url, -1)
            cb.store()
            self.author_note.set_text("Link copied")

    def _on_model_combo(self, combo: Gtk.ComboBoxText) -> None:
        if self._updating:
            return
        idx = combo.get_active()
        if 0 <= idx < len(self._presets):
            self.model_entry.set_text(self._presets[idx][1])

    def _on_app_picked(self, combo: Gtk.ComboBoxText) -> None:
        if self._updating:
            return
        txt = combo.get_active_text() or ""
        if txt == "(Whole screen)":
            self.priv_entry.set_text("")
        elif txt:
            self.priv_entry.set_text(txt)

    def _on_add_pref(self, _b: Gtk.Button) -> None:
        txt = self.pref_entry.get_text().strip()
        if txt:
            self.pref_entry.set_text("")
            send_event({"type": "add_preference", "text": txt})

    def _on_add_app_note(self, _b: Gtk.Button) -> None:
        app = self.note_app_entry.get_text().strip()
        note = self.note_text_entry.get_text().strip()
        if app and note:
            self.note_text_entry.set_text("")
            send_event({"type": "app_note_action", "action": "add", "app": app, "note": note})

    def _on_copy_diag(self, _b: Gtk.Button) -> None:
        st = self._state
        report = (
            f"Freefall Linux 0.3.0 (Linux Edition by Dr. Abdul Hamid — https://github.com/appscluster/freefall)\n"
            f"Connection: {st.get('conn_status')}\n"
            f"Provider: {st.get('provider')}\n"
            f"STT: {st.get('stt')}\n"
            f"Mode: {st.get('mode')} | Drive allowed: {st.get('drive_consent')}\n"
            f"Buddy: {st.get('show_buddy')} | Drawings: {st.get('drawing_on')}\n"
        )
        cb = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
        cb.set_text(report, -1)
        cb.store()
        self.diag_note.set_text("Copied to clipboard")

    def _selected_voice_name(self) -> str:
        vi = self.voice_combo.get_active()
        if 0 <= vi < len(self._voice_presets):
            return self._voice_presets[vi][1]
        return str(self._state.get("voice_name") or "bm_george")

    def _on_voice_combo_changed(self, combo: Gtk.ComboBoxText) -> None:
        if self._updating:
            return
        vi = combo.get_active()
        if not (0 <= vi < len(self._voice_presets)):
            return
        lbl, vid = self._voice_presets[vi]
        self._updating = True
        try:
            other = self.gen_voice_combo if combo is self.voice_combo else self.voice_combo
            if other.get_active() != vi:
                other.set_active(vi)
        finally:
            self._updating = False
        self.status_note.set_text(f"Voice set to {lbl}")
        send_event(
            {
                "type": "set_voice",
                "voice": vid,
                "rate": int(self.rate_scale.get_value()),
            }
        )

    def _on_display_combo_changed(self, combo: Gtk.ComboBoxText) -> None:
        if self._updating:
            return
        idx = combo.get_active()
        if not (0 <= idx < len(self._display_choices)):
            return
        did, lbl = self._display_choices[idx]
        self.status_note.set_text(f"Capture screen set to {lbl}")
        send_event({"type": "set_display", "display": did})

    def _on_test_speak(self, _b: Gtk.Button) -> None:
        send_event(
            {
                "type": "test_speak",
                "voice": self._selected_voice_name(),
                "rate": int(self.rate_scale.get_value()),
            }
        )

    def _on_save(self, _b: Gtk.Button) -> None:
        provider = self.model_entry.get_text().strip()
        stt_idx = self.stt_combo.get_active()
        stt = self._stt_presets[stt_idx][1] if 0 <= stt_idx < len(self._stt_presets) else "whisper:small"
        lang_idx = self.lang_combo.get_active()
        lang = self._langs[lang_idx][1] if 0 <= lang_idx < len(self._langs) else "auto"
        tol_idx = self.tol_combo.get_active()
        pointer_tolerance = self._tolerances[tol_idx][1] if 0 <= tol_idx < len(self._tolerances) else "standard"
        ptt_idx = self.ptt_combo.get_active()
        ptt_shortcut = self._ptt_choices[ptt_idx] if 0 <= ptt_idx < len(self._ptt_choices) else "Ctrl+Space"
        slot_idx = self.key_slot_combo.get_active()
        key_vendor = self._key_slots[slot_idx][1] if 0 <= slot_idx < len(self._key_slots) else ""
        api_key = self.api_key_entry.get_text()
        self.api_key_entry.set_text("")
        self.status_note.set_text("Saving and restarting brain…")
        send_event(
            {
                "type": "save_settings",
                "provider": provider,
                "stt": stt,
                "private_app": self.priv_entry.get_text().strip(),
                "allow_drive": self.sw_drive.get_active(),
                "speak_replies": self.sw_speak.get_active(),
                "speak_on_voice": self.sw_speak_on_voice.get_active(),
                "show_buddy": self.sw_buddy.get_active(),
                "follow_cursor": self.sw_follow.get_active(),
                "drawing_on": self.sw_draw.get_active(),
                "memory_enabled": self.sw_memory.get_active(),
                "confirm_risky": self.sw_confirm.get_active(),
                "countdown_s": int(self.countdown_spin.get_value()),
                "voice_language": lang,
                "voice_name": self._selected_voice_name(),
                "voice_rate": int(self.rate_scale.get_value()),
                "pointer_tolerance": pointer_tolerance,
                "ptt_shortcut": ptt_shortcut,
                "openai_compatible_base_url": self.base_url_entry.get_text().strip(),
                "api_key_vendor": key_vendor,
                "api_key": api_key,
            }
        )

    def sync_state(self, msg: dict) -> None:
        self._state = msg
        self._updating = True
        try:
            conn = msg.get("conn_status", "connected")
            self.gen_dot.set_color(0x38C98B if conn == "connected" else (0xFFBB2E if conn == "connecting" else 0xFF5577))
            self.gen_status.set_text(
                "Connected to local brain" if conn == "connected" else (msg.get("conn_detail") or conn)
            )
            self.sw_buddy.set_active(bool(msg.get("show_buddy", True)))
            self.sw_follow.set_active(bool(msg.get("follow_cursor", True)))
            self.sw_draw.set_active(bool(msg.get("drawing_on", True)))
            self.sw_speak.set_active(bool(msg.get("speak_replies", False)))
            self.sw_speak_on_voice.set_active(bool(msg.get("speak_on_voice", True)))
            self.sw_drive.set_active(bool(msg.get("drive_consent", False)))
            self.sw_confirm.set_active(bool(msg.get("confirm_risky", True)))
            self.sw_memory.set_active(bool(msg.get("memory_enabled", False)))
            self.countdown_spin.set_value(int(msg.get("countdown_s", 30)))
            self.rate_scale.set_value(int(msg.get("voice_rate", 50)))

            provider = msg.get("provider", "fake:demo")
            presets = msg.get("presets") or []
            new_p = [(str(p[0]), str(p[1])) for p in presets]
            if new_p and new_p != self._presets:
                self._presets = new_p
                self.model_combo.remove_all()
                ai = 0
                for i, (lbl, spec) in enumerate(self._presets):
                    self.model_combo.append_text(f"{lbl}  ({spec})")
                    if spec == provider:
                        ai = i
                self.model_combo.set_active(ai)
            if not self.model_entry.has_focus():
                self.model_entry.set_text(provider)

            base_url = msg.get("openai_compatible_base_url") or ""
            if not self.base_url_entry.has_focus():
                self.base_url_entry.set_text(base_url)

            stt = msg.get("stt", "whisper:small")
            stt_presets = msg.get("stt_presets") or []
            new_s = [(str(p[0]), str(p[1])) for p in stt_presets]
            if new_s and (new_s != self._stt_presets or self.stt_combo.get_active() == -1):
                self._stt_presets = new_s
                self.stt_combo.remove_all()
                si = 0
                for i, (lbl, spec) in enumerate(self._stt_presets):
                    self.stt_combo.append_text(f"{lbl}  ({spec})")
                    if spec == stt:
                        si = i
                self.stt_combo.set_active(si)

            lang = msg.get("voice_language", "auto")
            for i, (_lbl, code) in enumerate(self._langs):
                if code == lang:
                    self.lang_combo.set_active(i)
                    break

            voice_name = msg.get("voice_name", "bm_george")
            voice_presets = msg.get("voice_presets") or []
            new_v = [(str(p[0]), str(p[1])) for p in voice_presets]
            if new_v and (new_v != self._voice_presets or self.voice_combo.get_active() == -1):
                self._voice_presets = new_v
                for combo in (self.voice_combo, self.gen_voice_combo):
                    combo.remove_all()
                vi = 0
                for i, (lbl, vid) in enumerate(self._voice_presets):
                    self.voice_combo.append_text(lbl)
                    self.gen_voice_combo.append_text(lbl)
                    if vid == voice_name:
                        vi = i
                self.voice_combo.set_active(vi)
                self.gen_voice_combo.set_active(vi)
            else:
                for i, (_lbl, vid) in enumerate(self._voice_presets):
                    if vid == voice_name:
                        self.voice_combo.set_active(i)
                        self.gen_voice_combo.set_active(i)
                        break

            cap_disp = int(msg.get("capture_display", 0))
            raw_displays = msg.get("display_choices") or []
            new_d = [(int(d[0]), str(d[1])) for d in raw_displays]
            if new_d and (new_d != self._display_choices or self.display_combo.get_active() == -1):
                self._display_choices = new_d
                self.display_combo.remove_all()
                di = 0
                for i, (did, lbl) in enumerate(self._display_choices):
                    self.display_combo.append_text(lbl)
                    if did == cap_disp:
                        di = i
                self.display_combo.set_active(di)
            else:
                for i, (did, _lbl) in enumerate(self._display_choices):
                    if did == cap_disp:
                        self.display_combo.set_active(i)
                        break

            tol = msg.get("pointer_tolerance", "standard")
            for i, (_lbl, code) in enumerate(self._tolerances):
                if code == tol:
                    self.tol_combo.set_active(i)
                    break

            ptt = msg.get("ptt_shortcut", "Ctrl+Space")
            if ptt in self._ptt_choices:
                self.ptt_combo.set_active(self._ptt_choices.index(ptt))

            priv = msg.get("private_app") or ""
            if not self.priv_entry.has_focus():
                self.priv_entry.set_text(priv)

            # Running apps picker
            apps = msg.get("running_apps") or []
            self.app_picker_combo.remove_all()
            self.app_picker_combo.append_text("(Whole screen)")
            a_idx = 0
            for i, app in enumerate(apps, start=1):
                self.app_picker_combo.append_text(str(app))
                if str(app) == priv:
                    a_idx = i
            self.app_picker_combo.set_active(a_idx)

            # Speech model statuses
            for child in self.speech_models_box.get_children():
                self.speech_models_box.remove(child)
            statuses = msg.get("speech_status") or []
            if not statuses:
                lbl = Gtk.Label(label="Click Refresh to inspect on-device speech models.")
                lbl.set_xalign(0.0)
                lbl.get_style_context().add_class("ff-caption")
                self.speech_models_box.pack_start(lbl, False, False, 0)
            else:
                for mid, st in statuses:
                    r = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                    ml = Gtk.Label(label=str(mid))
                    ml.set_xalign(0.0)
                    ml.get_style_context().add_class("ff-mono")
                    badge = Gtk.Label(label=str(st))
                    badge.get_style_context().add_class("ff-badge-ready" if st == "ready" else "ff-badge-missing")
                    act_name = "remove" if st == "ready" else "install"
                    act_lbl = "Remove" if st == "ready" else "Install"
                    btn = Gtk.Button(label=act_lbl)
                    btn.get_style_context().add_class("ff-secondary-btn")
                    btn.connect(
                        "clicked",
                        lambda _b, a=act_name, m=str(mid): send_event(
                            {"type": "speech_model_action", "action": a, "model": m}
                        ),
                    )
                    set_pointer_cursor(btn)
                    r.pack_start(ml, True, True, 0)
                    r.pack_start(badge, False, False, 0)
                    r.pack_end(btn, False, False, 0)
                    self.speech_models_box.pack_start(r, False, False, 0)
            self.speech_models_box.show_all()

            # Memory summary
            prefs = msg.get("memory_preferences") or []
            mtasks = msg.get("memory_tasks") or []
            if not prefs and not mtasks:
                self.mem_summary_lbl.set_text("Nothing remembered yet.")
            else:
                lines = [f"Preference: {p}" for p in prefs[:4]] + [f"Task: {t}" for t in mtasks[:4]]
                self.mem_summary_lbl.set_text("\n".join(lines))

            # Per-app notes list
            for child in self.notes_list_box.get_children():
                self.notes_list_box.remove(child)
            raw_notes = msg.get("app_notes_json")
            apps_map = {}
            if raw_notes:
                try:
                    parsed = json.loads(raw_notes)
                    apps_map = parsed.get("apps") or {}
                except Exception:
                    apps_map = {}
            if not apps_map:
                nl = Gtk.Label(label="No per-app notes yet.")
                nl.set_xalign(0.0)
                nl.get_style_context().add_class("ff-caption")
                self.notes_list_box.pack_start(nl, False, False, 0)
            else:
                for app_name, note_lines in sorted(apps_map.items()):
                    r = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                    txt = f"{app_name}: {'; '.join(str(x) for x in note_lines[:2])}"
                    al = Gtk.Label(label=txt)
                    al.set_xalign(0.0)
                    al.set_ellipsize(Pango.EllipsizeMode.END)
                    al.get_style_context().add_class("ff-caption")
                    rm = Gtk.Button(label="Remove")
                    rm.get_style_context().add_class("ff-link-btn")
                    rm.connect(
                        "clicked",
                        lambda _b, a=str(app_name): send_event(
                            {"type": "app_note_action", "action": "remove", "app": a, "note": ""}
                        ),
                    )
                    set_pointer_cursor(rm)
                    r.pack_start(al, True, True, 0)
                    r.pack_end(rm, False, False, 0)
                    self.notes_list_box.pack_start(r, False, False, 0)
            self.notes_list_box.show_all()

            fb = msg.get("feedback")
            if fb:
                self.status_note.set_text(str(fb))
        finally:
            self._updating = False


class HistoryWindow(Gtk.Window):
    """Split-pane History window (760 x 500) matching macOS HistoryView.swift."""

    def __init__(self) -> None:
        super().__init__(title="Freefall History")
        self.set_default_size(760, 500)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.connect("delete-event", lambda _w, _e: (self.hide(), True)[1])

        self._tasks: list[dict] = []
        self._audit: dict = {}
        self._selected_id: str | None = None
        self._tab = "tasks"

        outer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.add(outer)

        # Left sidebar (250px): Tasks / Callers switcher + search + grouped list
        left = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        left.set_size_request(255, -1)
        left.get_style_context().add_class("ff-sidebar")
        left.set_border_width(10)
        outer.pack_start(left, False, False, 0)

        tab_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
        self.tab_tasks_btn = Gtk.Button(label="Tasks")
        self.tab_audit_btn = Gtk.Button(label="Who's using")
        for btn, key in ((self.tab_tasks_btn, "tasks"), (self.tab_audit_btn, "audit")):
            btn.get_style_context().add_class("ff-secondary-btn")
            btn.connect("clicked", lambda _b, k=key: self._set_tab(k))
            set_pointer_cursor(btn)
            tab_row.pack_start(btn, True, True, 0)
        left.pack_start(tab_row, False, False, 0)

        self.search_entry = Gtk.Entry()
        self.search_entry.set_placeholder_text("Search tasks or callers")
        self.search_entry.get_style_context().add_class("ff-input")
        self.search_entry.connect("changed", lambda _e: self._rebuild_list())
        left.pack_start(self.search_entry, False, False, 0)

        l_scroll = Gtk.ScrolledWindow()
        l_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.list_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3)
        l_scroll.add(self.list_box)
        left.pack_start(l_scroll, True, True, 0)

        # Right detail pane
        r_scroll = Gtk.ScrolledWindow()
        r_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.detail_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        self.detail_box.set_margin_start(20)
        self.detail_box.set_margin_end(20)
        self.detail_box.set_margin_top(18)
        self.detail_box.set_margin_bottom(18)
        r_scroll.add(self.detail_box)
        outer.pack_start(r_scroll, True, True, 0)

    def _set_tab(self, key: str) -> None:
        self._tab = key
        self._rebuild_list()
        self._rebuild_detail()

    def sync_tasks(self, tasks: list[dict], audit_json: str | None = None) -> None:
        self._tasks = list(tasks)
        if audit_json:
            try:
                self._audit = json.loads(audit_json)
            except Exception:
                self._audit = {}
        if self._selected_id is None and self._tasks:
            self._selected_id = str(self._tasks[0].get("id", ""))
        self._rebuild_list()
        self._rebuild_detail()

    def _filtered(self) -> list[dict]:
        q = self.search_entry.get_text().strip().lower()
        return [
            t
            for t in self._tasks
            if not q
            or q in str(t.get("title", "")).lower()
            or q in str(t.get("source", "Desktop")).lower()
        ]

    def _rebuild_list(self) -> None:
        for child in self.list_box.get_children():
            self.list_box.remove(child)
        vis = self._filtered()
        if not vis:
            lbl = Gtk.Label(label="No tasks yet.")
            lbl.set_xalign(0.0)
            lbl.get_style_context().add_class("ff-callout")
            self.list_box.pack_start(lbl, False, False, 6)
            self.list_box.show_all()
            return
        now_day = time.localtime().tm_yday
        groups: dict[str, list[dict]] = {"Today": [], "Yesterday": [], "Earlier": []}
        for t in vis:
            ms = int(t.get("started_ms") or 0)
            day = time.localtime(ms / 1000.0).tm_yday if ms > 0 else now_day
            if day == now_day:
                groups["Today"].append(t)
            elif day == now_day - 1:
                groups["Yesterday"].append(t)
            else:
                groups["Earlier"].append(t)
        for gname in ("Today", "Yesterday", "Earlier"):
            items = groups[gname]
            if not items:
                continue
            gh = Gtk.Label(label=gname.upper())
            gh.set_xalign(0.0)
            gh.set_margin_top(6)
            gh.get_style_context().add_class("ff-section-hdr")
            self.list_box.pack_start(gh, False, False, 0)
            for t in items:
                tid = str(t.get("id", ""))
                btn = Gtk.Button()
                btn.get_style_context().add_class("ff-hist-row")
                if tid == self._selected_id:
                    btn.get_style_context().add_class("ff-hist-row-selected")
                row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                row.pack_start(DotIndicator(7, 0x38C98B if t.get("landed") else 0xFF5577), False, False, 0)
                tl = Gtk.Label(label=str(t.get("title", "")))
                tl.set_xalign(0.0)
                tl.set_ellipsize(Pango.EllipsizeMode.END)
                tl.get_style_context().add_class("ff-body")
                row.pack_start(tl, True, True, 0)
                src = str(t.get("source") or "Desktop")
                sl = Gtk.Label(label=src)
                sl.get_style_context().add_class("ff-keycap")
                row.pack_end(sl, False, False, 0)
                dl = Gtk.Label(label=format_duration_ms(int(t.get("duration_ms") or 0)))
                dl.get_style_context().add_class("ff-mono")
                row.pack_end(dl, False, False, 0)
                btn.add(row)
                btn.connect("clicked", lambda _b, i=tid: self._select(i))
                set_pointer_cursor(btn)
                self.list_box.pack_start(btn, False, False, 0)
        self.list_box.show_all()

    def _select(self, tid: str) -> None:
        self._tab = "tasks"
        self._selected_id = tid
        self._rebuild_list()
        self._rebuild_detail()

    def _rebuild_detail(self) -> None:
        for child in self.detail_box.get_children():
            self.detail_box.remove(child)
        if self._tab == "audit":
            hdr = Gtk.Label(label="Who's using Freefall")
            hdr.set_xalign(0.0)
            hdr.get_style_context().add_class("ff-title")
            self.detail_box.pack_start(hdr, False, False, 0)
            path_lbl = Gtk.Label(label=f"Audit log: {self._audit.get('path', '~/.local/share/freefall/audit.jsonl')}")
            path_lbl.set_xalign(0.0)
            path_lbl.set_selectable(True)
            path_lbl.get_style_context().add_class("ff-caption")
            self.detail_box.pack_start(path_lbl, False, False, 0)

            clients = self._audit.get("clients") or []
            ccard = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            ccard.get_style_context().add_class("ff-card")
            if not clients:
                el = Gtk.Label(label="No external or voice calls logged yet.")
                el.set_xalign(0.0)
                el.get_style_context().add_class("ff-callout")
                ccard.pack_start(el, False, False, 0)
            else:
                for c in clients:
                    r = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                    cl = Gtk.Label(label=str(c.get("client", "unknown")))
                    cl.get_style_context().add_class("ff-keycap")
                    r.pack_start(cl, False, False, 0)
                    info = Gtk.Label(
                        label=f"{c.get('calls', 0)} calls · last: {c.get('last_time', '')} ({c.get('last_op', '')})"
                    )
                    info.set_xalign(0.0)
                    info.set_ellipsize(Pango.EllipsizeMode.END)
                    info.get_style_context().add_class("ff-body")
                    r.pack_start(info, True, True, 0)
                    ccard.pack_start(r, False, False, 0)
            self.detail_box.pack_start(ccard, False, False, 0)

            events = self._audit.get("events") or []
            if events:
                eh = Gtk.Label(label="RECENT CALLER ACTIVITY")
                eh.set_xalign(0.0)
                eh.get_style_context().add_class("ff-section-hdr")
                self.detail_box.pack_start(eh, False, False, 0)
                ecard = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=5)
                ecard.get_style_context().add_class("ff-card")
                for ev in events[:20]:
                    r = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                    r.pack_start(DotIndicator(6, 0x38C98B if ev.get("ok", True) else 0xFF5577), False, False, 0)
                    ts = str(ev.get("time", ""))[-8:]
                    txt = f"{ts}  [{ev.get('client', '')}] {ev.get('op', '')}  {ev.get('detail', '')}"
                    el = Gtk.Label(label=txt)
                    el.set_xalign(0.0)
                    el.set_ellipsize(Pango.EllipsizeMode.END)
                    el.get_style_context().add_class("ff-caption")
                    r.pack_start(el, True, True, 0)
                    ecard.pack_start(r, False, False, 0)
                self.detail_box.pack_start(ecard, False, False, 0)
            self.detail_box.show_all()
            return
        vis = self._filtered()
        task = next((t for t in vis if str(t.get("id", "")) == self._selected_id), vis[0] if vis else None)
        if task is None:
            empty = Gtk.Label(label="Select a task on the left to inspect its actions and timing.")
            empty.set_xalign(0.0)
            empty.get_style_context().add_class("ff-callout")
            self.detail_box.pack_start(empty, False, False, 12)
            self.detail_box.show_all()
            return

        title = Gtk.Label(label=str(task.get("title", "")))
        title.set_xalign(0.0)
        title.set_line_wrap(True)
        title.get_style_context().add_class("ff-title")
        self.detail_box.pack_start(title, False, False, 0)

        steps = task.get("steps") or []
        src = str(task.get("source") or "Desktop")
        meta = Gtk.Label(
            label=f"Source: {src} · {str(task.get('mode', '')).capitalize()} · {len(steps)} actions · {format_duration_ms(int(task.get('duration_ms') or 0))}"
        )
        meta.set_xalign(0.0)
        meta.get_style_context().add_class("ff-callout")
        self.detail_box.pack_start(meta, False, False, 0)

        notes = task.get("notes") or []
        if notes:
            ncard = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
            ncard.get_style_context().add_class("ff-card")
            nl = Gtk.Label(label="\n".join(str(n) for n in notes))
            nl.set_xalign(0.0)
            nl.set_line_wrap(True)
            nl.set_selectable(True)
            nl.get_style_context().add_class("ff-body")
            ncard.pack_start(nl, False, False, 0)
            self.detail_box.pack_start(ncard, False, False, 0)

        # Action timing list
        if steps:
            scard = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
            scard.get_style_context().add_class("ff-card")
            max_ms = max(1, max(int(s.get("duration_ms") or 0) for s in steps))
            for i, s in enumerate(steps, start=1):
                r = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
                st = s.get("status", "done")
                r.pack_start(DotIndicator(7, 0x38C98B if st == "done" else 0xFF5577), False, False, 0)
                sl = Gtk.Label(label=f"{i}. {s.get('text', '')}")
                sl.set_xalign(0.0)
                sl.set_ellipsize(Pango.EllipsizeMode.END)
                sl.get_style_context().add_class("ff-body")
                r.pack_start(sl, True, True, 0)
                dur = int(s.get("duration_ms") or 0)
                pb = Gtk.ProgressBar()
                pb.set_fraction(min(1.0, max(0.06, dur / max_ms)))
                pb.set_size_request(80, 6)
                pb.set_valign(Gtk.Align.CENTER)
                r.pack_start(pb, False, False, 0)
                dl = Gtk.Label(label=format_duration_ms(dur))
                dl.get_style_context().add_class("ff-mono")
                r.pack_end(dl, False, False, 0)
                scard.pack_start(r, False, False, 0)
            self.detail_box.pack_start(scard, False, False, 0)

        # Replay in Dry-run + Copy log
        btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        t_title = str(task.get("title", ""))
        replay = Gtk.Button(label="Replay in Dry-run")
        replay.get_style_context().add_class("ff-secondary-btn")
        replay.connect(
            "clicked",
            lambda _b, prompt=t_title: (
                send_event({"type": "set_mode", "mode": "dry-run"}),
                send_event({"type": "submit", "prompt": prompt, "replay": True}),
            ),
        )
        set_pointer_cursor(replay)
        btns.pack_start(replay, False, False, 0)

        copy_log = Gtk.Button(label="Copy log")
        copy_log.get_style_context().add_class("ff-secondary-btn")
        log_text = "\n".join(f"{s.get('text', '')}\t{format_duration_ms(int(s.get('duration_ms') or 0))}" for s in steps)
        copy_log.connect(
            "clicked",
            lambda _b, txt=log_text: (
                Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(txt or t_title, -1),
                Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).store(),
            ),
        )
        set_pointer_cursor(copy_log)
        btns.pack_start(copy_log, False, False, 0)
        self.detail_box.pack_start(btns, False, False, 0)
        self.detail_box.show_all()


def main() -> None:
    gtk_settings = Gtk.Settings.get_default()
    if gtk_settings is not None:
        gtk_settings.set_property("gtk-application-prefer-dark-theme", True)
    provider = Gtk.CssProvider()
    provider.load_from_data(CSS)
    Gtk.StyleContext.add_provider_for_screen(
        Gdk.Screen.get_default(),
        provider,
        Gtk.STYLE_PROVIDER_PRIORITY_USER,
    )

    win = FreefallWindow()
    settings_win = SettingsWindow()
    history_win = HistoryWindow()
    settings_win.set_transient_for(win)
    settings_win.set_type_hint(Gdk.WindowTypeHint.DIALOG)
    history_win.set_transient_for(win)

    def _raise_front(target: Gtk.Window) -> None:
        target.set_transient_for(win)
        target.show_all()
        target.deiconify()
        ts = Gtk.get_current_event_time() or Gdk.CURRENT_TIME
        target.set_keep_above(True)
        target.present_with_time(ts)
        gdk_win = target.get_window()
        if gdk_win is not None:
            gdk_win.raise_()
            gdk_win.focus(ts)
        GLib.timeout_add(120, lambda: (target.set_keep_above(False), False)[1])

    def open_settings_win() -> None:
        _raise_front(settings_win)

    def open_history_win() -> None:
        _raise_front(history_win)

    win.on_open_settings = open_settings_win
    win.on_open_history = open_history_win
    win.show_all()

    screen = Gdk.Screen.get_default()
    overlay: FreefallOverlay | None = None
    if (screen is not None and screen.is_composited() and screen.get_rgba_visual() is not None) or (
        os.environ.get("FREEFALL_FORCE_OVERLAY") == "1"
    ):
        overlay = FreefallOverlay()

    def open_tray_menu() -> None:
        menu = Gtk.Menu()
        for label, cb in (
            ("Open Freefall", lambda _m: (win.show_all(), win.present(), win.ask_entry.grab_focus())),
            ("History", lambda _m: open_history_win()),
            ("Settings…", lambda _m: open_settings_win()),
            ("Stop Active Task", lambda _m: send_event({"type": "stop"})),
            ("Quit Freefall", lambda _m: (send_event({"type": "quit"}), Gtk.main_quit())),
        ):
            mi = Gtk.MenuItem(label=label)
            mi.connect("activate", cb)
            menu.append(mi)
        menu.show_all()
        menu.popup_at_pointer(None)

    def dispatch(msg: dict) -> bool:
        kind = str(msg.get("type", ""))
        if kind.startswith("overlay_"):
            if overlay is not None:
                overlay.apply_message(msg)
            return False
        if kind == "open_window":
            w = msg.get("window")
            if w == "settings":
                open_settings_win()
            elif w == "history":
                open_history_win()
            elif w == "menu":
                open_tray_menu()
            else:
                win.show_all()
                win.present()
            return False
        if kind == "quit":
            if overlay is not None:
                overlay.hide()
            settings_win.hide()
            history_win.hide()
            Gtk.main_quit()
            return False
        if kind == "state":
            settings_win.sync_state(msg)
            history_win.sync_tasks(msg.get("recent_tasks") or [], msg.get("audit_json"))
        return win.apply_message(msg)

    def reader() -> None:
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            GLib.idle_add(dispatch, msg)
        GLib.idle_add(Gtk.main_quit)

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    send_event({"type": "ready"})
    Gtk.main()


if __name__ == "__main__":
    main()
