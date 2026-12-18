"""Tests for Task 8: manual `freefall serve` owner-token warning and `runs/` permissions."""

from __future__ import annotations

import os
import sys

import pytest

from freefall import cli
from freefall.clock import SessionClock
from freefall.config import Config
from freefall.telemetry import Telemetry


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX file modes")
def test_telemetry_tightens_group_readable_runs_dir_and_refuses_writable(tmp_path):
    readable = tmp_path / "runs-readable"
    readable.mkdir(mode=0o755)
    os.chmod(readable, 0o755)
    t = Telemetry(readable, SessionClock())
    t.event("ok")
    t.close()
    assert readable.stat().st_mode & 0o777 == 0o700
    assert t.path.stat().st_mode & 0o777 == 0o600

    writable = tmp_path / "runs-writable"
    writable.mkdir()
    os.chmod(writable, 0o777)
    with pytest.raises(PermissionError, match="chmod 700"):
        Telemetry(writable, SessionClock())


def test_cmd_serve_warns_when_owner_token_missing(monkeypatch, capsys):
    async def fake_serve(host, port, cfg):
        return None

    monkeypatch.setattr("freefall.server.serve", fake_serve)
    monkeypatch.setattr(cli, "_config_from_args", lambda _args: Config(provider="fake:demo", decider="local"))
    monkeypatch.delenv("FREEFALL_OWNER_TOKEN", raising=False)

    args = cli.build_parser().parse_args(["serve", "--host", "127.0.0.1", "--port", "18765"])
    cli.cmd_serve(args)
    err = capsys.readouterr().err
    assert "FREEFALL_OWNER_TOKEN is not set" in err

    monkeypatch.setenv("FREEFALL_OWNER_TOKEN", "a" * 64)
    cli.cmd_serve(args)
    err2 = capsys.readouterr().err
    assert "FREEFALL_OWNER_TOKEN is not set" not in err2
