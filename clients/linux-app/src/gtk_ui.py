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
.ff-popover {
    background-color: #1D1F26;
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

/* Ask field container (40px rounded sunken surface, Canopy focus border) */
.ff-ask-box {
    background-color: #15171C;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 8px;
    padding: 4px 8px 4px 6px;
    min-height: 32px;
}
.ff-ask-box-focused {
    border: 1.5px solid rgba(255, 114, 70, 0.65);
}
.ff-ask-entry {
    background-color: transparent;
    background-image: none;
    border: none;
    box-shadow: none;
    color: #F3F4F7;
    caret-color: #FF7246;
    font-size: 12.5px;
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

/* Keycap pill */
.ff-keycap {
    background-color: #15171C;
    border: 1px solid rgba(255, 255, 255, 0.15);
    border-radius: 6px;
    padding: 1px 6px;
    font-family: monospace;
    font-size: 10.5px;
    font-weight: 600;
    color: #F3F4F7;
}

/* Segmented Mode control (4 pills inside sunken tray) */
.ff-seg-tray {
    background-color: #15171C;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 8px;
    padding: 2px;
}
.ff-seg-btn {
    background-color: transparent;
    background-image: none;
    border: none;
    border-radius: 6px;
    color: #A4A9B5;
    padding: 4px 6px;
    font-size: 11.5px;
    font-weight: 600;
    box-shadow: none;
    min-height: 24px;
}
.ff-seg-btn:hover {
    color: #F3F4F7;
    background-color: rgba(255, 255, 255, 0.05);
}
.ff-seg-btn:checked {
    background-color: #FF6233;
    color: #FFFFFF;
}
.ff-seg-btn:disabled, .ff-seg-btn:disabled label {
    color: #828896;
    opacity: 1.0;
}
.ff-seg-btn:checked:disabled, .ff-seg-btn:checked:disabled label {
    background-color: rgba(255, 98, 51, 0.65);
    color: #FFFFFF;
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


class FreefallWindow(Gtk.Window):
    def __init__(self) -> None:
        super().__init__(title="Freefall")
        self.set_default_size(376, 460)
        self.set_size_request(376, -1)
        self.set_resizable(False)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.set_type_hint(Gdk.WindowTypeHint.DIALOG)
        self.get_style_context().add_class("ff-popover")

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

        # 1. Header: DropMark + "Freefall" ... [status dot] Ready [⚙]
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
        top.pack_start(hdr, False, False, 0)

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
        top.pack_start(self.ask_box, False, False, 0)

        # 5. Talk hint row: Hold [Ctrl+Space] to talk from any app   Instant: "scroll down"
        hint_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=5)
        hint_row.set_margin_top(6)
        h1 = Gtk.Label(label="Hold")
        h1.get_style_context().add_class("ff-caption")
        self.keycap_lbl = Gtk.Label(label="Ctrl+Space")
        self.keycap_lbl.get_style_context().add_class("ff-keycap")
        h2 = Gtk.Label(label="to talk")
        h2.get_style_context().add_class("ff-caption")
        h3 = Gtk.Label(label='Instant: "scroll down"')
        h3.get_style_context().add_class("ff-ink3")
        h3.set_ellipsize(Pango.EllipsizeMode.END)
        hint_row.pack_start(h1, False, False, 0)
        hint_row.pack_start(self.keycap_lbl, False, False, 0)
        hint_row.pack_start(h2, False, False, 0)
        hint_row.pack_end(h3, False, False, 0)
        top.pack_start(hint_row, False, False, 0)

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

        # Scrollable middle activity area (Confirm / Answer / Now / Recent)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_min_content_height(150)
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

        stop_btn = Gtk.Button(label="■ Stop")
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
        self.stack.set_visible_child_name("settings")

    def _open_history(self) -> None:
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
        timeout_s = float(msg.get("timeout_s", 5.0))
        now = time.monotonic()
        self._confirm_deadline = now + max(1.0, timeout_s)
        self._confirm_arm_at = now + 0.25
        self.confirm_summary.set_text(summary)
        self.confirm_allow_btn.set_sensitive(False)
        show_hidden_box(self.confirm_wrap)
        self.present()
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
            if conn_status == "unreachable":
                self.status_lbl.set_text("Not reachable")
                self.status_dot.set_color(0xFF5577)
            elif conn_status == "connecting":
                self.status_lbl.set_text("Connecting")
                self.status_dot.set_color(0xFFBB2E)
            elif self._listening:
                self.status_lbl.set_text("Listening")
                self.status_dot.set_color(0xFF7246)
            elif self._active:
                self.status_lbl.set_text(status_label)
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
            self.keycap_lbl.set_text(msg.get("ptt_shortcut", "Ctrl+Space"))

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
            row.pack_start(DotIndicator(7, 0xFF7246), False, False, 0)
            lbl = Gtk.Label(label="Watching screen & thinking...")
            lbl.set_xalign(0.0)
            lbl.get_style_context().add_class("ff-callout")
            row.pack_start(lbl, True, True, 0)
            self.now_steps_box.pack_start(row, False, False, 0)
            return
        for s in steps[-6:]:
            st = s.get("status", "active")
            color = 0x38C98B if st == "done" else (0xFF5577 if st == "failed" else 0xFF7246)
            row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
            row.pack_start(DotIndicator(7, color), False, False, 0)
            lbl = Gtk.Label(label=str(s.get("text", "")))
            lbl.set_xalign(0.0)
            lbl.set_ellipsize(Pango.EllipsizeMode.END)
            lbl.get_style_context().add_class("ff-body" if st == "active" else "ff-callout")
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

        # 4. Drop Buddy + Speech Pill
        if self._show_buddy and (self._state != "idle" or self._flight or self._ripple or self._burst_t0):
            breath = math.sin(t * 2.0 * math.pi / 3.6)
            self._draw_buddy(cr, self._x, self._y, t, breath, now)
            if self._pill_text:
                self._draw_speech_pill(cr, self._x, self._y, self._pill_text, t)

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


def main() -> None:
    provider = Gtk.CssProvider()
    provider.load_from_data(CSS)
    Gtk.StyleContext.add_provider_for_screen(
        Gdk.Screen.get_default(),
        provider,
        Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
    )

    win = FreefallWindow()
    win.show_all()

    screen = Gdk.Screen.get_default()
    overlay: FreefallOverlay | None = None
    if (screen is not None and screen.is_composited() and screen.get_rgba_visual() is not None) or (
        os.environ.get("FREEFALL_FORCE_OVERLAY") == "1"
    ):
        overlay = FreefallOverlay()

    def dispatch(msg: dict) -> bool:
        kind = str(msg.get("type", ""))
        if kind.startswith("overlay_"):
            if overlay is not None:
                overlay.apply_message(msg)
            return False
        if kind == "quit" and overlay is not None:
            overlay.hide()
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
