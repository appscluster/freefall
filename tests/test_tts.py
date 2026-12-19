"""Unit tests for local Kokoro neural TTS helper and worker."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

from freefall import tts


def test_rate_to_speed_mapping():
    assert tts.rate_to_speed(0) == 0.75
    assert tts.rate_to_speed(50) == 1.0
    assert tts.rate_to_speed(100) == 1.35
    assert tts.rate_to_speed(-10) == 0.75
    assert tts.rate_to_speed(150) == 1.35


def test_lang_for_voice():
    assert tts.lang_for_voice("bm_george") == "en-gb"
    assert tts.lang_for_voice("bf_emma") == "en-gb"
    assert tts.lang_for_voice("af_heart") == "en-us"
    assert tts.lang_for_voice("am_michael") == "en-us"


def test_find_model_files_prefers_int8(tmp_path: Path):
    assert tts.find_model_files(tmp_path) is None
    (tmp_path / "voices-v1.0.bin").write_bytes(b"v")
    assert tts.find_model_files(tmp_path) is None
    (tmp_path / "kokoro-v1.0.onnx").write_bytes(b"fp32")
    found = tts.find_model_files(tmp_path)
    assert found is not None and found[0].name == "kokoro-v1.0.onnx"
    (tmp_path / "kokoro-v1.0.int8.onnx").write_bytes(b"int8")
    found = tts.find_model_files(tmp_path)
    assert found is not None and found[0].name == "kokoro-v1.0.int8.onnx"


def test_status_dict_reports_structure(tmp_path: Path):
    st = tts.status_dict(tmp_path)
    assert st["default_voice"] == "bm_george"
    assert st["model_ready"] is False
    assert st["engine"] == "system"
    assert any(v["id"] == "bm_george" for v in st["voices"])
    assert any(v["id"] == "system" for v in st["voices"])


def test_daemon_handles_quit_cleanly(tmp_path: Path):
    env = {"FREEFALL_TTS_DIR": str(tmp_path)}
    proc = subprocess.run(
        [sys.executable, "-m", "freefall.tts", "--daemon"],
        input=json.dumps({"cmd": "quit"}) + "\n",
        text=True,
        capture_output=True,
        env=env,
        timeout=10,
        check=True,
    )
    first = json.loads(proc.stdout.strip().splitlines()[0])
    assert first["event"] == "ready"
    assert first["engine"] == "system"
