"""Tests preventing accidental closing of browser tabs when switching tabs."""

from __future__ import annotations

from freefall.brain import prompt
from freefall.commands import parse_line
from freefall.elements import parse_table
from freefall.safety.gate import SafetyGate


def test_prompt_teaches_safe_browser_tab_switching():
    linux = prompt.system_prompt(platform="linux")
    assert "ctrl+1" in linux and "ctrl+shift+a" in linux and "ctrl+shift+t" in linux
    assert "left third" in linux
    assert "middle-click" in linux

    macos = prompt.system_prompt(platform="macos")
    assert "cmd+1" in macos and "cmd+shift+a" in macos and "cmd+shift+t" in macos


def test_element_table_aims_at_left_third_of_tabs():
    table = parse_table(
        {
            "table": "t1",
            "frame_seq": 1,
            "frame": [1920, 1080],
            "elements": [
                {"n": 1, "role": "tab", "title": "Gmail", "x": 200, "y": 20, "w": 180, "h": 32},
                {"n": 2, "role": "button", "title": "Reload", "x": 100, "y": 60, "w": 30, "h": 30},
            ],
        }
    )
    lines = table.lines("pixels")
    # Tab width 180 -> left third = 200 + 60 = 260 (away from right-edge × close button at ~365)
    assert any("#1 tab" in line and "@260,36" in line for line in lines)
    # Normal button still aims at center = 100 + 15 = 115
    assert any("#2 button" in line and "@115,75" in line for line in lines)


def test_safety_gate_floor_catches_tab_close_buttons_and_middle_clicks():
    close_tab_el = {"role": "button", "title": "Close tab", "x": 360, "y": 28, "w": 16, "h": 16}
    tab_child_close = {
        "role": "button",
        "title": "Close",
        "ancestor": "Gmail tab",
        "x": 360,
        "y": 28,
        "w": 16,
        "h": 16,
    }
    dialog_close = {
        "role": "button",
        "title": "Close",
        "dialog": "Cookie preferences",
        "x": 500,
        "y": 300,
        "w": 60,
        "h": 28,
    }
    tab_el = {"role": "tab", "title": "Gmail", "x": 200, "y": 20, "w": 180, "h": 32}

    click = parse_line("click 365 34", width=1920, height=1080)
    middle = parse_line("click 260 34 middle", width=1920, height=1080)
    left_tab = parse_line("click 260 34", width=1920, height=1080)

    assert SafetyGate.floor(click, targets=[close_tab_el])
    assert SafetyGate.floor(click, targets=[tab_child_close])
    assert SafetyGate.floor(middle, targets=[tab_el])
    # Clicking a normal tab with left click or dismissing a dialog stays allowed
    assert SafetyGate.floor(left_tab, targets=[tab_el]) == ""
    assert SafetyGate.floor(click, targets=[dialog_close]) == ""
