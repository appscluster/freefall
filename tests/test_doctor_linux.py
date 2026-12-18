"""Unit tests for Linux-native `freefall doctor` checks and remediation hints."""

from __future__ import annotations

from types import SimpleNamespace

from freefall import cli, linux_status


def test_detect_display_server():
    assert linux_status.detect_display_server({"XDG_SESSION_TYPE": "wayland", "DISPLAY": ":0"}) == "wayland"
    assert linux_status.detect_display_server({"WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}) == "wayland"
    assert linux_status.detect_display_server({"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0"}) == "x11"
    assert linux_status.detect_display_server({"DISPLAY": ":0"}) == "x11"
    assert linux_status.detect_display_server({}) == "none"


def test_linux_checks_and_fixes_x11_healthy():
    rows = linux_status.checks(
        env={"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0"},
        pipewire_ok=False,
        atspi_ok=True,
        client_path="/usr/local/bin/freefall-linux",
        check_client=False,
        mic_row=("Microphone", "not checked", "--voice needs pip install 'freefall[voice]'"),
    )
    by_name = {name: (status, why) for name, status, why in rows}
    assert by_name["Display server"][0] == "ok (X11)"
    assert by_name["AT-SPI bus"][0] == "ok"
    assert by_name["PipeWire"][0] == "optional"
    assert by_name["Linux client"][0] == "ok"
    assert linux_status.fixes(rows) == []


def test_linux_checks_and_fixes_wayland_missing_deps():
    rows = linux_status.checks(
        env={"XDG_SESSION_TYPE": "wayland", "WAYLAND_DISPLAY": "wayland-0"},
        pipewire_ok=False,
        atspi_ok=False,
        client_path=None,
        check_client=False,
    )
    fixes = linux_status.fixes(rows)
    assert any("at-spi2-core" in f for f in fixes)
    assert any("libpipewire-0.3-0t64" in f for f in fixes)
    assert any("freefall-linux" in f for f in fixes)
    assert all("x-apple.systempreferences" not in f for f in fixes)
    assert all("Quartz" not in f for f in fixes)


def test_linux_checks_no_display_server():
    rows = linux_status.checks(
        env={},
        pipewire_ok=True,
        atspi_ok=True,
        client_path="/usr/bin/freefall-linux",
        check_client=False,
    )
    fixes = linux_status.fixes(rows)
    assert len(fixes) == 1
    assert "DISPLAY" in fixes[0] and "--fake" in fixes[0]


def test_cmd_doctor_on_linux_has_no_quartz_or_macos_settings(monkeypatch, capsys):
    from freefall.capture import displays

    monkeypatch.setattr(cli, "sys", SimpleNamespace(platform="linux"))
    monkeypatch.setattr(
        cli,
        "_perm_checks_linux",
        lambda: linux_status.checks(
            env={"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0"},
            pipewire_ok=True,
            atspi_ok=True,
            client_path="/usr/bin/freefall-linux",
            check_client=False,
        ),
    )
    monkeypatch.setattr(displays, "list_displays", lambda: [])
    monkeypatch.setattr(displays, "cursor_position", lambda: (0.0, 0.0))
    monkeypatch.setattr(cli, "agent_accounts_check", lambda: ["ChatGPT (codex): not found"])
    monkeypatch.setattr(cli, "_port_open", lambda _h, _p: False)

    from freefall.config import Config

    monkeypatch.setattr(cli, "_config_from_args", lambda _args: Config(provider="fake:demo", decider="local", stt="fake"))
    args = cli.build_parser().parse_args(["doctor"])
    assert cli.cmd_doctor(args) == 0
    out = capsys.readouterr().out
    assert "Linux desktop environment (for freefall-linux):" in out
    assert "Display server" in out
    assert "Quartz" not in out
    assert "x-apple.systempreferences" not in out
    assert "Freefall.app" not in out
