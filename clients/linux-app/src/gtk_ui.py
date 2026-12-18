#!/usr/bin/env python3
"""Native GTK3 desktop UI for freefall-linux-app.

Driven by the Rust supervisor over newline-delimited JSON on stdin/stdout.
Provides real native GTK3 widgets: blinking text caret, copy/paste, pointer &
I-beam cursors, hover/focus/active states, scrollable activity log, Onboarding,
Settings, and interactive Confirmation banner.
"""

from __future__ import annotations

import json
import sys
import threading
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk, Pango  # noqa: E402

CSS = b"""
window {
    background-color: #14171d;
    color: #e6ebf2;
}
.header-bar {
    background-color: #191d26;
    border-bottom: 1px solid #262d3b;
    padding: 12px 16px;
}
.brand-title {
    font-size: 16px;
    font-weight: 700;
    color: #f3f6fb;
    letter-spacing: -0.2px;
}
.status-pill {
    background-color: #222836;
    border: 1px solid #30384b;
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-weight: 600;
    color: #b7c2d6;
}
.status-pill-active {
    background-color: #123222;
    border-color: #1f6b43;
    color: #7ee2a8;
}
.status-pill-warn {
    background-color: #38280e;
    border-color: #8a5a12;
    color: #fcd34d;
}
.status-pill-error {
    background-color: #3a171a;
    border-color: #992930;
    color: #fca5a5;
}
.ghost-btn {
    background-color: #202634;
    background-image: none;
    border: 1px solid #30384b;
    border-radius: 8px;
    color: #d6deec;
    padding: 5px 12px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
}
.ghost-btn:hover {
    background-color: #2a3244;
    border-color: #44506a;
    color: #ffffff;
}
.ghost-btn:active {
    background-color: #1c222e;
}
.ask-entry {
    background-color: #0e1116;
    background-image: none;
    color: #f4f7fc;
    caret-color: #60a5fa;
    border: 1px solid #333c4f;
    border-radius: 9px;
    min-height: 34px;
    padding: 4px 12px;
    font-size: 13px;
    box-shadow: none;
}
.ask-entry:focus {
    border-color: #3b82f6;
}
.primary-btn {
    background-color: #2563eb;
    background-image: none;
    border: 1px solid #3b82f6;
    border-radius: 10px;
    color: #ffffff;
    padding: 8px 18px;
    font-size: 13px;
    font-weight: 600;
    box-shadow: none;
}
.primary-btn:hover {
    background-color: #3b82f6;
}
.primary-btn:disabled {
    background-color: #252c3b;
    border-color: #30384b;
    color: #6f7c94;
}
.run-btn {
    background-color: #16a34a;
    background-image: none;
    border: 1px solid #22c55e;
    border-radius: 9px;
    color: #ffffff;
    min-height: 34px;
    padding: 4px 18px;
    font-size: 13px;
    font-weight: 600;
    box-shadow: none;
}
.run-btn:hover {
    background-color: #22c55e;
}
.stop-btn {
    background-color: #dc2626;
    background-image: none;
    border: 1px solid #ef4444;
    border-radius: 9px;
    color: #ffffff;
    min-height: 34px;
    padding: 4px 18px;
    font-size: 13px;
    font-weight: 600;
    box-shadow: none;
}
.stop-btn:hover {
    background-color: #ef4444;
}
.mic-btn {
    background-color: #1b2230;
    background-image: none;
    border: 1px solid #3b82f6;
    border-radius: 9px;
    color: #93c5fd;
    min-height: 34px;
    padding: 4px 12px;
    font-size: 12.5px;
    font-weight: 600;
    box-shadow: none;
}
.mic-btn:hover {
    background-color: #243047;
    color: #ffffff;
}
.mic-btn:disabled, .mic-btn:disabled label {
    background-color: #191e28;
    border-color: #2c3445;
    color: #8c9ab2;
    opacity: 1.0;
}
.mic-btn-listening {
    background-color: #16a34a;
    background-image: none;
    border: 1px solid #22c55e;
    border-radius: 9px;
    color: #ffffff;
    min-height: 34px;
    padding: 4px 12px;
    font-size: 12.5px;
    font-weight: 700;
    box-shadow: none;
}
.mic-btn-listening:hover {
    background-color: #22c55e;
}
.mode-btn {
    background-color: #1b202b;
    background-image: none;
    border: 1px solid #2c3445;
    border-radius: 8px;
    color: #b4bfd4;
    padding: 6px 10px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
}
.mode-btn:hover {
    background-color: #252c3b;
    color: #eef2fa;
}
.mode-btn:checked {
    background-color: #1d4ed8;
    border-color: #3b82f6;
    color: #ffffff;
}
.mode-btn:disabled, .mode-btn:disabled label {
    color: #9ba8bf;
    background-color: #191e28;
    border-color: #2c3445;
    opacity: 1.0;
}
.mode-btn:checked:disabled, .mode-btn:checked:disabled label {
    color: #e0ecff;
    background-color: #1e3a6e;
    border-color: #3b82f6;
    opacity: 1.0;
}
.panel-box {
    background-color: #0e1116;
    border: 1px solid #262d3b;
    border-radius: 10px;
}
.activity-view {
    background-color: #0e1116;
    color: #d6deec;
    font-size: 12.5px;
    padding: 10px;
}
.activity-view text {
    background-color: #0e1116;
    color: #d6deec;
}
.notice-banner {
    background-color: #2c2210;
    border: 1px solid #785314;
    border-radius: 8px;
    padding: 8px 12px;
    color: #fde68a;
    font-size: 12px;
}
.error-banner {
    background-color: #311518;
    border: 1px solid #7f232a;
    border-radius: 8px;
    padding: 8px 12px;
    color: #fecaca;
    font-size: 12px;
}
.confirm-card {
    background-color: #281f0e;
    border: 1px solid #d97706;
    border-radius: 10px;
    padding: 12px 14px;
}
.confirm-title {
    font-size: 12px;
    font-weight: 700;
    color: #fbbf24;
}
.muted-label {
    color: #8c98ae;
    font-size: 11.5px;
}
.section-heading {
    color: #f1f5fb;
    font-size: 14px;
    font-weight: 700;
}
.field-label {
    color: #a9b4c8;
    font-size: 12px;
    font-weight: 600;
}
scrollbar {
    background-color: #0d121c;
    border: none;
}
scrollbar slider {
    background-color: #334155;
    border-radius: 4px;
    min-width: 6px;
    min-height: 24px;
}
scrollbar slider:hover {
    background-color: #475569;
}
.footer-bar {
    background-color: #171b23;
    border-top: 1px solid #242b38;
    padding: 8px 16px;
}
combobox button {
    background-color: #0e1116;
    background-image: none;
    color: #f4f7fc;
    border: 1px solid #333c4f;
    border-radius: 8px;
    padding: 6px 10px;
    box-shadow: none;
}
combobox button:hover {
    border-color: #4b5a78;
}
"""


def set_pointer_cursor(widget: Gtk.Widget) -> None:
    def _on_realize(w: Gtk.Widget) -> None:
        win = w.get_window()
        if win is not None:
            cursor = Gdk.Cursor.new_from_name(w.get_display(), "pointer")
            if cursor is not None:
                win.set_cursor(cursor)

    widget.connect("realize", _on_realize)


def send_event(payload: dict) -> None:
    sys.stdout.write(json.dumps(payload, separators=(",", ":")) + "\n")
    sys.stdout.flush()


class FreefallWindow(Gtk.Window):
    def __init__(self) -> None:
        super().__init__(title="Freefall")
        self.set_default_size(480, 500)
        self.set_size_request(440, 440)
        self.set_position(Gtk.WindowPosition.CENTER)

        self._updating = False
        self._first_focus_done = False
        self._tray_registered = False
        self._active = False
        self._listening = False
        self._drive_consent = False
        self._current_mode = "dry-run"
        self._stt_presets: list[tuple[str, str]] = [
            ("Parakeet v3 (on-device, local)", "parakeet:v3"),
            ("Whisper Small (on-device, local)", "whisper:small"),
            ("Local Whisper Server (localhost)", "whisper-local"),
            ("OpenAI Transcribe (cloud, needs key)", "openai:gpt-4o-mini-transcribe"),
            ("Off (text only)", "off"),
        ]
        self._onboarding_step = "model"
        self._confirm_id: str | None = None
        self._confirm_deadline: float = 0.0
        self._confirm_arm_at: float = 0.0
        self._confirm_timer_id: int | None = None
        self._presets: list[tuple[str, str]] = [
            ("Demo (offline, no model)", "fake:demo"),
            ("Ollama Local (gemma4:12b)", "ollama:gemma4:12b"),
            ("Anthropic Claude Sonnet", "anthropic:claude-sonnet-4-6"),
            ("OpenAI GPT-4o", "openai:gpt-4o"),
            ("Google Gemini 2.5 Flash", "gemini:gemini-2.5-flash"),
        ]
        self._last_esc = 0.0

        self.connect("delete-event", self._on_delete_event)
        self.connect("key-press-event", self._on_key_press)

        root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.add(root)

        # ---- Header ----
        header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        header.get_style_context().add_class("header-bar")
        root.pack_start(header, False, False, 0)

        brand = Gtk.Label(label="Freefall")
        brand.get_style_context().add_class("brand-title")
        header.pack_start(brand, False, False, 0)

        self.status_pill = Gtk.Label(label="Ready · Idle")
        self.status_pill.get_style_context().add_class("status-pill")
        self.status_pill.set_ellipsize(Pango.EllipsizeMode.END)
        header.pack_start(self.status_pill, False, False, 0)

        spacer = Gtk.Box()
        header.pack_start(spacer, True, True, 0)

        self.settings_btn = Gtk.Button(label="Settings")
        self.settings_btn.get_style_context().add_class("ghost-btn")
        self.settings_btn.connect("clicked", self._on_toggle_settings)
        set_pointer_cursor(self.settings_btn)
        header.pack_end(self.settings_btn, False, False, 0)

        # ---- Stack (Ask / Settings / Onboarding) ----
        self.stack = Gtk.Stack()
        self.stack.set_transition_type(Gtk.StackTransitionType.CROSSFADE)
        self.stack.set_transition_duration(120)
        root.pack_start(self.stack, True, True, 0)

        self.stack.add_named(self._build_ask_page(), "ask")
        self.stack.add_named(self._build_settings_page(), "settings")
        self.stack.add_named(self._build_onboarding_page(), "onboarding")

        # ---- Footer ----
        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        footer.get_style_context().add_class("footer-bar")
        root.pack_end(footer, False, False, 0)

        hint = Gtk.Label(label="Esc twice stops everything")
        hint.get_style_context().add_class("muted-label")
        footer.pack_start(hint, False, False, 0)

        self.model_footer = Gtk.Label(label="")
        self.model_footer.get_style_context().add_class("muted-label")
        self.model_footer.set_ellipsize(Pango.EllipsizeMode.END)
        footer.pack_end(self.model_footer, False, False, 0)

    # ---------------------------------------------------------------- Pages

    def _build_ask_page(self) -> Gtk.Widget:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        box.set_margin_top(14)
        box.set_margin_bottom(14)
        box.set_margin_start(16)
        box.set_margin_end(16)

        # Mic button + Prompt input + Run/Stop
        ask_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        box.pack_start(ask_row, False, False, 0)

        self.mic_btn = Gtk.Button(label="Talk")
        self.mic_btn.get_style_context().add_class("mic-btn")
        self.mic_btn.set_tooltip_text("Click to talk (or hold Ctrl+Space from any app)")
        self.mic_btn.connect("clicked", lambda _b: send_event({"type": "toggle_mic"}))
        set_pointer_cursor(self.mic_btn)
        ask_row.pack_start(self.mic_btn, False, False, 0)

        self.ask_entry = Gtk.Entry()
        self.ask_entry.set_placeholder_text("Ask Freefall to do something...")
        self.ask_entry.get_style_context().add_class("ask-entry")
        self.ask_entry.connect("activate", self._on_submit)
        ask_row.pack_start(self.ask_entry, True, True, 0)

        self.action_btn = Gtk.Button(label="Run")
        self.action_btn.get_style_context().add_class("run-btn")
        self.action_btn.connect("clicked", self._on_action_clicked)
        set_pointer_cursor(self.action_btn)
        ask_row.pack_end(self.action_btn, False, False, 0)

        # Talk shortcut hint
        self.talk_hint = Gtk.Label(label='Hold Ctrl+Space to talk from any app  ·  Instant: "scroll down"')
        self.talk_hint.set_xalign(0.0)
        self.talk_hint.get_style_context().add_class("muted-label")
        box.pack_start(self.talk_hint, False, False, 0)

        # Mode segmented buttons
        mode_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        mode_row.set_homogeneous(True)
        box.pack_start(mode_row, False, False, 0)

        self.mode_buttons: dict[str, Gtk.ToggleButton] = {}
        mode_meta = [
            ("dry-run", "Dry-run", "Plans actions without clicking or typing"),
            ("background", "Background", "Acts on one private app via accessibility without moving the mouse"),
            ("guide", "Guide", "Draws annotations and answer cards; never clicks or types"),
            ("drive", "Drive", "Controls your real mouse and keyboard (requires Allow Drive in Settings)"),
        ]
        for key, label, tip in mode_meta:
            btn = Gtk.ToggleButton(label=label)
            btn.get_style_context().add_class("mode-btn")
            btn.set_tooltip_text(tip)
            btn.connect("toggled", self._on_mode_toggled, key)
            set_pointer_cursor(btn)
            mode_row.pack_start(btn, True, True, 0)
            self.mode_buttons[key] = btn

        self.mode_note = Gtk.Label(label="Dry-run plans steps without clicking or typing.")
        self.mode_note.set_xalign(0.0)
        self.mode_note.set_line_wrap(True)
        self.mode_note.get_style_context().add_class("muted-label")
        box.pack_start(self.mode_note, False, False, 0)

        # Optional Private-mode target app row (shown when Background selected or private app set)
        self.private_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        priv_lbl = Gtk.Label(label="Target app:")
        priv_lbl.get_style_context().add_class("field-label")
        self.private_row.pack_start(priv_lbl, False, False, 0)

        self.private_entry = Gtk.Entry()
        self.private_entry.set_placeholder_text("e.g. Firefox, Files, Code (required for Background)")
        self.private_entry.get_style_context().add_class("ask-entry")
        self.private_entry.connect("changed", self._on_private_changed)
        self.private_row.pack_start(self.private_entry, True, True, 0)
        box.pack_start(self.private_row, False, False, 0)
        self.private_row.set_no_show_all(True)

        # Inline feedback / error banner
        self.banner_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.banner_label = Gtk.Label(label="")
        self.banner_label.set_xalign(0.0)
        self.banner_label.set_line_wrap(True)
        self.banner_box.pack_start(self.banner_label, True, True, 0)
        self.banner_fix_btn = Gtk.Button(label="Open Settings")
        self.banner_fix_btn.get_style_context().add_class("ghost-btn")
        self.banner_fix_btn.connect("clicked", lambda _b: self._open_settings())
        set_pointer_cursor(self.banner_fix_btn)
        self.banner_box.pack_end(self.banner_fix_btn, False, False, 0)
        box.pack_start(self.banner_box, False, False, 0)
        self.banner_box.set_no_show_all(True)

        # Confirmation card (hidden unless brain sends confirm.request)
        self.confirm_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.confirm_box.get_style_context().add_class("confirm-card")
        self.confirm_title = Gtk.Label(label="Confirm action")
        self.confirm_title.set_xalign(0.0)
        self.confirm_title.get_style_context().add_class("confirm-title")
        self.confirm_box.pack_start(self.confirm_title, False, False, 0)

        self.confirm_summary = Gtk.Label(label="")
        self.confirm_summary.set_xalign(0.0)
        self.confirm_summary.set_line_wrap(True)
        self.confirm_box.pack_start(self.confirm_summary, False, False, 0)

        c_btns = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.confirm_cancel_btn = Gtk.Button(label="Cancel (Esc)")
        self.confirm_cancel_btn.get_style_context().add_class("ghost-btn")
        self.confirm_cancel_btn.connect("clicked", lambda _b: self._reply_confirm(False))
        set_pointer_cursor(self.confirm_cancel_btn)
        c_btns.pack_end(self.confirm_cancel_btn, False, False, 0)

        self.confirm_allow_btn = Gtk.Button(label="Allow Now")
        self.confirm_allow_btn.get_style_context().add_class("run-btn")
        self.confirm_allow_btn.connect("clicked", lambda _b: self._reply_confirm(True))
        set_pointer_cursor(self.confirm_allow_btn)
        c_btns.pack_end(self.confirm_allow_btn, False, False, 0)
        self.confirm_box.pack_start(c_btns, False, False, 0)
        box.pack_start(self.confirm_box, False, False, 0)
        self.confirm_box.set_no_show_all(True)

        # Activity & response feed
        act_header = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        act_title = Gtk.Label(label="Activity")
        act_title.get_style_context().add_class("field-label")
        act_header.pack_start(act_title, False, False, 0)

        self.spinner = Gtk.Spinner()
        act_header.pack_end(self.spinner, False, False, 0)
        box.pack_start(act_header, False, False, 0)

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.get_style_context().add_class("panel-box")
        self.activity_view = Gtk.TextView()
        self.activity_view.set_editable(False)
        self.activity_view.set_cursor_visible(False)
        self.activity_view.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        self.activity_view.set_left_margin(10)
        self.activity_view.set_right_margin(10)
        self.activity_view.set_top_margin(8)
        self.activity_view.set_bottom_margin(8)
        self.activity_view.get_style_context().add_class("activity-view")
        scroll.add(self.activity_view)
        box.pack_start(scroll, True, True, 0)

        return box

    def _build_settings_page(self) -> Gtk.Widget:
        outer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        outer.pack_start(scroll, True, True, 0)

        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
        box.set_margin_top(14)
        box.set_margin_bottom(14)
        box.set_margin_start(16)
        box.set_margin_end(16)
        scroll.add(box)

        heading = Gtk.Label(label="Settings")
        heading.set_xalign(0.0)
        heading.get_style_context().add_class("section-heading")
        box.pack_start(heading, False, False, 0)

        # Model preset combo + custom spec entry
        m_lbl = Gtk.Label(label="Model")
        m_lbl.set_xalign(0.0)
        m_lbl.get_style_context().add_class("field-label")
        box.pack_start(m_lbl, False, False, 0)

        self.settings_combo = Gtk.ComboBoxText()
        self.settings_combo.connect("changed", self._on_settings_combo_changed)
        box.pack_start(self.settings_combo, False, False, 0)

        self.settings_provider_entry = Gtk.Entry()
        self.settings_provider_entry.set_placeholder_text("provider:model (e.g. ollama:gemma4:12b)")
        self.settings_provider_entry.get_style_context().add_class("ask-entry")
        box.pack_start(self.settings_provider_entry, False, False, 0)

        # Voice & Speech-to-Text
        v_lbl = Gtk.Label(label="Voice — Speech to text (Hold Ctrl+Space or click Talk)")
        v_lbl.set_xalign(0.0)
        v_lbl.get_style_context().add_class("field-label")
        box.pack_start(v_lbl, False, False, 0)

        self.stt_combo = Gtk.ComboBoxText()
        box.pack_start(self.stt_combo, False, False, 0)

        speak_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        s_col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        s_lbl = Gtk.Label(label="Speak replies aloud")
        s_lbl.set_xalign(0.0)
        s_lbl.get_style_context().add_class("field-label")
        s_sub = Gtk.Label(label="Speaks replies locally (spd-say) or streams voice_out; Esc stops at once")
        s_sub.set_xalign(0.0)
        s_sub.set_line_wrap(True)
        s_sub.get_style_context().add_class("muted-label")
        s_col.pack_start(s_lbl, False, False, 0)
        s_col.pack_start(s_sub, False, False, 0)
        speak_row.pack_start(s_col, True, True, 0)

        test_voice_btn = Gtk.Button(label="Test")
        test_voice_btn.get_style_context().add_class("ghost-btn")
        test_voice_btn.set_valign(Gtk.Align.CENTER)
        test_voice_btn.connect("clicked", lambda _b: send_event({"type": "test_speak"}))
        set_pointer_cursor(test_voice_btn)
        speak_row.pack_end(test_voice_btn, False, False, 0)

        self.speak_switch = Gtk.Switch()
        self.speak_switch.set_valign(Gtk.Align.CENTER)
        set_pointer_cursor(self.speak_switch)
        speak_row.pack_end(self.speak_switch, False, False, 0)
        box.pack_start(speak_row, False, False, 0)

        # Allow Drive switch (placed high in Settings so mouse/keyboard opt-in is immediately visible)
        drive_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        d_col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        d_lbl = Gtk.Label(label="Allow Drive mode (Mouse & Keyboard control)")
        d_lbl.set_xalign(0.0)
        d_lbl.get_style_context().add_class("field-label")
        d_sub = Gtk.Label(label="Lets Freefall move your mouse, click, and type via XTest/Portal. Esc twice stops.")
        d_sub.set_xalign(0.0)
        d_sub.set_line_wrap(True)
        d_sub.get_style_context().add_class("muted-label")
        d_col.pack_start(d_lbl, False, False, 0)
        d_col.pack_start(d_sub, False, False, 0)
        drive_row.pack_start(d_col, True, True, 0)

        self.drive_switch = Gtk.Switch()
        self.drive_switch.set_valign(Gtk.Align.CENTER)
        set_pointer_cursor(self.drive_switch)
        drive_row.pack_end(self.drive_switch, False, False, 0)
        box.pack_start(drive_row, False, False, 0)

        # Private app
        p_lbl = Gtk.Label(label="Private-mode app (optional)")
        p_lbl.set_xalign(0.0)
        p_lbl.get_style_context().add_class("field-label")
        box.pack_start(p_lbl, False, False, 0)

        self.settings_private_entry = Gtk.Entry()
        self.settings_private_entry.set_placeholder_text("Leave blank for full screen, or enter an app name")
        self.settings_private_entry.get_style_context().add_class("ask-entry")
        box.pack_start(self.settings_private_entry, False, False, 0)

        # API Key (masked, keyring only)
        k_lbl = Gtk.Label(label="API key (stored in desktop keyring, never on disk)")
        k_lbl.set_xalign(0.0)
        k_lbl.get_style_context().add_class("field-label")
        box.pack_start(k_lbl, False, False, 0)

        self.api_key_entry = Gtk.Entry()
        self.api_key_entry.set_visibility(False)
        self.api_key_entry.set_placeholder_text("Optional — needed only for cloud providers")
        self.api_key_entry.get_style_context().add_class("ask-entry")
        box.pack_start(self.api_key_entry, False, False, 0)

        self.settings_note = Gtk.Label(label="")
        self.settings_note.set_xalign(0.0)
        self.settings_note.set_line_wrap(True)
        self.settings_note.get_style_context().add_class("muted-label")
        box.pack_start(self.settings_note, False, False, 0)

        btn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        btn_row.set_margin_top(8)
        btn_row.set_margin_bottom(12)
        btn_row.set_margin_start(16)
        btn_row.set_margin_end(16)
        back_btn = Gtk.Button(label="Back")
        back_btn.get_style_context().add_class("ghost-btn")
        back_btn.connect("clicked", lambda _b: self._open_ask())
        set_pointer_cursor(back_btn)
        btn_row.pack_start(back_btn, False, False, 0)

        self.save_settings_btn = Gtk.Button(label="Save & Restart Brain")
        self.save_settings_btn.get_style_context().add_class("primary-btn")
        self.save_settings_btn.connect("clicked", self._on_save_settings)
        set_pointer_cursor(self.save_settings_btn)
        btn_row.pack_end(self.save_settings_btn, False, False, 0)
        outer.pack_end(btn_row, False, False, 0)

        return outer

    def _build_onboarding_page(self) -> Gtk.Widget:
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
        box.set_margin_top(18)
        box.set_margin_bottom(18)
        box.set_margin_start(18)
        box.set_margin_end(18)

        self.onb_heading = Gtk.Label(label="Welcome to Freefall")
        self.onb_heading.set_xalign(0.0)
        self.onb_heading.get_style_context().add_class("section-heading")
        box.pack_start(self.onb_heading, False, False, 0)

        self.onb_body = Gtk.Label(
            label="Pick the model you want to use. Freefall starts in safe Dry-run mode so you can see what it plans before it ever acts."
        )
        self.onb_body.set_xalign(0.0)
        self.onb_body.set_line_wrap(True)
        self.onb_body.get_style_context().add_class("muted-label")
        box.pack_start(self.onb_body, False, False, 0)

        self.onb_combo = Gtk.ComboBoxText()
        box.pack_start(self.onb_combo, False, False, 0)

        self.onb_disclosure_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.onb_disclosure_box.get_style_context().add_class("notice-banner")
        self.onb_disclosure_lbl = Gtk.Label(label="")
        self.onb_disclosure_lbl.set_xalign(0.0)
        self.onb_disclosure_lbl.set_line_wrap(True)
        self.onb_disclosure_box.pack_start(self.onb_disclosure_lbl, False, False, 0)
        box.pack_start(self.onb_disclosure_box, False, False, 0)
        self.onb_disclosure_box.set_no_show_all(True)

        spacer = Gtk.Box()
        box.pack_start(spacer, True, True, 0)

        btn_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        self.onb_back_btn = Gtk.Button(label="Back")
        self.onb_back_btn.get_style_context().add_class("ghost-btn")
        self.onb_back_btn.connect("clicked", self._on_onboarding_back)
        set_pointer_cursor(self.onb_back_btn)
        btn_row.pack_start(self.onb_back_btn, False, False, 0)
        self.onb_back_btn.set_no_show_all(True)

        self.onb_next_btn = Gtk.Button(label="Continue")
        self.onb_next_btn.get_style_context().add_class("primary-btn")
        self.onb_next_btn.connect("clicked", self._on_onboarding_next)
        set_pointer_cursor(self.onb_next_btn)
        btn_row.pack_end(self.onb_next_btn, False, False, 0)
        box.pack_end(btn_row, False, False, 0)

        return box

    # ---------------------------------------------------------------- Events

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

    def _on_toggle_settings(self, _btn: Gtk.Button) -> None:
        if self.stack.get_visible_child_name() == "settings":
            self._open_ask()
        else:
            self._open_settings()

    def _open_settings(self) -> None:
        self.stack.set_visible_child_name("settings")
        self.settings_btn.set_label("Ask")

    def _open_ask(self) -> None:
        self.stack.set_visible_child_name("ask")
        self.settings_btn.set_label("Settings")
        self.ask_entry.grab_focus()

    def _on_submit(self, _entry: Gtk.Entry) -> None:
        if self._active:
            return
        text = self.ask_entry.get_text().strip()
        if not text:
            self._show_banner("Type a task above before clicking Run.", is_error=False, show_fix=False)
            self.ask_entry.grab_focus()
            return
        self.ask_entry.set_text("")
        send_event({"type": "submit", "prompt": text})

    def _on_action_clicked(self, _btn: Gtk.Button) -> None:
        if self._active:
            send_event({"type": "stop"})
        else:
            self._on_submit(self.ask_entry)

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

    def _on_settings_combo_changed(self, combo: Gtk.ComboBoxText) -> None:
        if self._updating:
            return
        idx = combo.get_active()
        if 0 <= idx < len(self._presets):
            self.settings_provider_entry.set_text(self._presets[idx][1])

    def _on_save_settings(self, _btn: Gtk.Button) -> None:
        provider = self.settings_provider_entry.get_text().strip()
        stt_idx = self.stt_combo.get_active()
        stt = self._stt_presets[stt_idx][1] if 0 <= stt_idx < len(self._stt_presets) else "parakeet:v3"
        private_app = self.settings_private_entry.get_text().strip()
        allow_drive = self.drive_switch.get_active()
        speak_replies = self.speak_switch.get_active()
        api_key = self.api_key_entry.get_text()
        self.api_key_entry.set_text("")
        self.settings_note.set_text("Saving settings and restarting brain...")
        send_event(
            {
                "type": "save_settings",
                "provider": provider,
                "stt": stt,
                "private_app": private_app,
                "allow_drive": allow_drive,
                "speak_replies": speak_replies,
                "api_key": api_key,
            }
        )

    def _on_onboarding_next(self, _btn: Gtk.Button) -> None:
        if self._onboarding_step == "model":
            idx = self.onb_combo.get_active()
            provider = self._presets[idx][1] if 0 <= idx < len(self._presets) else self._presets[0][1]
            self._onboarding_step = "disclosure"
            self.onb_heading.set_text("Privacy disclosure")
            self.onb_body.set_text("Please review what Freefall shares before any screen frame is captured:")
            self.onb_combo.hide()
            self.onb_disclosure_lbl.set_text(
                f"Active model: {provider}\n"
                "Freefall shares your screen only while a task is running. Password fields are blacked out before leaving your computer. Press Esc twice anytime to stop."
            )
            self.onb_disclosure_box.set_no_show_all(False)
            self.onb_disclosure_box.show_all()
            self.onb_disclosure_box.set_no_show_all(True)
            self.onb_back_btn.show()
            self.onb_next_btn.set_label("I Understand & Continue")
            self.onb_next_btn.get_style_context().remove_class("primary-btn")
            self.onb_next_btn.get_style_context().add_class("run-btn")
        else:
            idx = self.onb_combo.get_active()
            provider = self._presets[idx][1] if 0 <= idx < len(self._presets) else self._presets[0][1]
            send_event({"type": "accept_onboarding", "provider": provider})

    def _on_onboarding_back(self, _btn: Gtk.Button) -> None:
        self._onboarding_step = "model"
        self.onb_heading.set_text("Welcome to Freefall")
        self.onb_body.set_text(
            "Pick the model you want to use. Freefall starts in safe Dry-run mode so you can see what it plans before it ever acts."
        )
        self.onb_combo.show()
        self.onb_disclosure_box.hide()
        self.onb_back_btn.hide()
        self.onb_next_btn.set_label("Continue")
        self.onb_next_btn.get_style_context().remove_class("run-btn")
        self.onb_next_btn.get_style_context().add_class("primary-btn")

    # ---------------------------------------------------------------- Confirm

    def _show_confirm(self, msg: dict) -> None:
        self._confirm_id = msg.get("confirm_id", "")
        summary = msg.get("summary", "Confirm action")
        timeout_s = float(msg.get("timeout_s", 15.0))
        now = time.monotonic()
        self._confirm_deadline = now + max(1.0, timeout_s)
        self._confirm_arm_at = now + 0.25
        self.confirm_summary.set_text(summary)
        self.confirm_allow_btn.set_sensitive(False)
        self.confirm_box.set_no_show_all(False)
        self.confirm_box.show_all()
        self.confirm_box.set_no_show_all(True)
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
        self.confirm_box.hide()
        send_event({"type": "confirm_reply", "confirm_id": cid, "approved": approved})

    # ---------------------------------------------------------------- State Sync

    def _show_banner(self, text: str | None, is_error: bool, show_fix: bool) -> None:
        if not text:
            self.banner_box.hide()
            return
        ctx = self.banner_box.get_style_context()
        ctx.remove_class("notice-banner")
        ctx.remove_class("error-banner")
        ctx.add_class("error-banner" if is_error else "notice-banner")
        self.banner_label.set_text(text)
        self.banner_box.set_no_show_all(False)
        self.banner_box.show_all()
        self.banner_box.set_no_show_all(True)
        self.banner_fix_btn.set_visible(show_fix)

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
        if kind == "confirm":
            self._show_confirm(msg)
            return False
        if kind != "state":
            return False

        self._updating = True
        try:
            self._tray_registered = bool(msg.get("tray_registered", False))
            self._active = bool(msg.get("active", False))
            self._listening = bool(msg.get("listening", False))
            self._drive_consent = bool(msg.get("drive_consent", False))
            self._current_mode = msg.get("mode", "dry-run")
            provider = msg.get("provider", "fake:demo")
            stt = msg.get("stt", "parakeet:v3")
            speak_replies = bool(msg.get("speak_replies", False))
            ptt_shortcut = msg.get("ptt_shortcut", "Ctrl+Space")
            private_app = msg.get("private_app") or ""

            # Populate model & STT presets once / when updated
            presets = msg.get("presets")
            if isinstance(presets, list) and presets:
                new_presets = [(str(p[0]), str(p[1])) for p in presets]
                if new_presets != self._presets:
                    self._presets = new_presets
                    self._rebuild_combos(provider)
            elif self.onb_combo.get_active() == -1:
                self._rebuild_combos(provider)

            stt_presets = msg.get("stt_presets")
            if isinstance(stt_presets, list) and stt_presets:
                new_stt = [(str(p[0]), str(p[1])) for p in stt_presets]
                if new_stt != self._stt_presets or self.stt_combo.get_active() == -1:
                    self._stt_presets = new_stt
                    self._rebuild_stt_combo(stt)
            elif self.stt_combo.get_active() == -1:
                self._rebuild_stt_combo(stt)

            # Mic button state + talk hint
            mctx = self.mic_btn.get_style_context()
            if self._listening:
                self.mic_btn.set_label("Send Voice")
                mctx.remove_class("mic-btn")
                mctx.add_class("mic-btn-listening")
            else:
                self.mic_btn.set_label("Talk")
                mctx.remove_class("mic-btn-listening")
                mctx.add_class("mic-btn")
            self.mic_btn.set_sensitive(not self._active or self._listening)
            stt_note = "Voice off (enable in Settings)" if stt == "off" else f"STT: {stt}"
            self.talk_hint.set_text(f"Hold {ptt_shortcut} from any app or click Talk  ·  {stt_note}")

            # Mode description note
            mode_notes = {
                "dry-run": "Dry-run plans steps without clicking or typing.",
                "background": "Background acts inside Target app via accessibility without moving your mouse.",
                "guide": "Guide draws on-screen annotations and answers; never clicks or types.",
                "drive": "Drive controls your real mouse and keyboard (XTest/Portal). Move mouse or press Esc twice to stop.",
            }
            self.mode_note.set_text(mode_notes.get(self._current_mode, ""))

            # Status badge
            status_label = msg.get("status_label", "Idle")
            badge = msg.get("badge", "Idle")
            if self._listening:
                pill_text = "Listening · Mic active"
            elif self._active:
                pill_text = f"{status_label} · {badge}"
            else:
                pill_text = f"Ready · {badge}"
            self.status_pill.set_text(pill_text)
            pctx = self.status_pill.get_style_context()
            for cls in ("status-pill-active", "status-pill-warn", "status-pill-error"):
                pctx.remove_class(cls)
            if self._listening:
                pctx.add_class("status-pill-warn")
            elif self._active:
                pctx.add_class("status-pill-active")
            elif status_label == "Error":
                pctx.add_class("status-pill-error")
            elif status_label == "Paused":
                pctx.add_class("status-pill-warn")

            # Action button + spinner
            actx = self.action_btn.get_style_context()
            if self._listening:
                self.action_btn.set_label("Cancel")
                actx.remove_class("run-btn")
                actx.add_class("stop-btn")
                self.spinner.start()
            elif self._active:
                self.action_btn.set_label("Stop")
                actx.remove_class("run-btn")
                actx.add_class("stop-btn")
                self.spinner.start()
            else:
                self.action_btn.set_label("Run")
                actx.remove_class("stop-btn")
                actx.add_class("run-btn")
                self.spinner.stop()

            # Mode buttons
            for k, btn in self.mode_buttons.items():
                btn.set_active(k == self._current_mode)
                btn.set_sensitive(not self._active)

            # Private app field visibility
            if self._current_mode == "background" or bool(private_app):
                self.private_row.set_no_show_all(False)
                self.private_row.show_all()
                self.private_row.set_no_show_all(True)
            else:
                self.private_row.hide()
            if self.private_entry.get_text() != private_app and not self.private_entry.has_focus():
                self.private_entry.set_text(private_app)

            # Settings fields
            if not self.settings_provider_entry.has_focus():
                self.settings_provider_entry.set_text(provider)
            if not self.settings_private_entry.has_focus():
                self.settings_private_entry.set_text(private_app)
            self.drive_switch.set_active(self._drive_consent)
            self.speak_switch.set_active(speak_replies)

            # View switch
            want_view = msg.get("view", "ask")
            if want_view == "onboarding":
                self.stack.set_visible_child_name("onboarding")
                self.settings_btn.hide()
            elif want_view == "settings":
                self.settings_btn.show()
                self._open_settings()
            else:
                self.settings_btn.show()
                if self.stack.get_visible_child_name() == "onboarding":
                    self._open_ask()
                elif not self._first_focus_done and self.stack.get_visible_child_name() == "ask":
                    self._first_focus_done = True
                    self.ask_entry.grab_focus()

            # Feedback banner
            feedback = msg.get("feedback")
            is_err = bool(msg.get("feedback_is_error", False))
            show_fix = bool(feedback and "Settings" in feedback)
            self._show_banner(feedback, is_err, show_fix)
            if self.stack.get_visible_child_name() == "settings" and feedback:
                self.settings_note.set_text(feedback)

            # Activity log
            steps = msg.get("steps", [])
            buf = self.activity_view.get_buffer()
            if steps:
                buf.set_text("\n".join(steps))
                end_iter = buf.get_end_iter()
                self.activity_view.scroll_to_iter(end_iter, 0.0, False, 0.0, 1.0)
            else:
                buf.set_text(
                    "Ready. Type a request, click Talk, or hold Ctrl+Space from any app.\n"
                    "• Dry-run plans without clicking or typing.\n"
                    "• Drive controls your real mouse & keyboard (enable in Settings)."
                )

            self.model_footer.set_text(f"{provider}  ·  stt:{stt}")
        finally:
            self._updating = False
        return False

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

    def reader() -> None:
        for line in sys.stdin:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            GLib.idle_add(win.apply_message, msg)
        GLib.idle_add(Gtk.main_quit)

    t = threading.Thread(target=reader, daemon=True)
    t.start()
    send_event({"type": "ready"})
    Gtk.main()


if __name__ == "__main__":
    main()
