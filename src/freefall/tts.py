"""Local neural text-to-speech (Kokoro ONNX) with fast streaming playback and fallback.

Runs completely offline using ``kokoro-onnx`` (``kokoro-v1.0.int8.onnx`` +
``voices-v1.0.bin``) and streams 24 kHz mono PCM16 directly to PipeWire
(``pw-cat``), PulseAudio (``paplay``), or ALSA (``aplay``).

When run with ``--daemon``, the ONNX session is loaded once and kept warm so
each spoken reply begins playing rapidly while subsequent clauses synthesize
in parallel, and ``stop`` cancels audio within milliseconds.
"""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import subprocess
import sys
import threading
from pathlib import Path
from typing import Any

DEFAULT_VOICE = "bm_george"

VOICE_PRESETS: tuple[tuple[str, str, str], ...] = (
    ("bm_george", "British Male — George (Kokoro)", "en-gb"),
    ("bm_daniel", "British Male — Daniel (Kokoro)", "en-gb"),
    ("bm_lewis", "British Male — Lewis (Kokoro)", "en-gb"),
    ("bm_fable", "British Male — Fable (Kokoro)", "en-gb"),
    ("bf_emma", "British Female — Emma (Kokoro)", "en-gb"),
    ("bf_isabella", "British Female — Isabella (Kokoro)", "en-gb"),
    ("af_heart", "US Female — Heart (Kokoro)", "en-us"),
    ("af_bella", "US Female — Bella (Kokoro)", "en-us"),
    ("af_sky", "US Female — Sky (Kokoro)", "en-us"),
    ("am_michael", "US Male — Michael (Kokoro)", "en-us"),
    ("am_adam", "US Male — Adam (Kokoro)", "en-us"),
    ("system", "System (espeak / spd-say)", "en"),
)

_MODEL_CANDIDATES = (
    "kokoro-v1.0.int8.onnx",
    "kokoro-v1.0.onnx",
    "kokoro-v1.0.fp16.onnx",
)


def model_dir() -> Path:
    override = os.environ.get("FREEFALL_TTS_DIR", "").strip()
    if override:
        return Path(override).expanduser()
    xdg = os.environ.get("XDG_DATA_HOME", "").strip()
    base = Path(xdg).expanduser() if xdg else Path.home() / ".local" / "share"
    return base / "freefall" / "tts" / "kokoro"


def find_model_files(directory: Path | None = None) -> tuple[Path, Path] | None:
    d = directory or model_dir()
    voices = d / "voices-v1.0.bin"
    if not voices.is_file():
        return None
    for name in _MODEL_CANDIDATES:
        candidate = d / name
        if candidate.is_file():
            return candidate, voices
    return None


def lang_for_voice(voice: str) -> str:
    v = voice.strip().lower()
    if v.startswith(("bm_", "bf_")):
        return "en-gb"
    if v.startswith(("am_", "af_")):
        return "en-us"
    if v.startswith(("jm_", "jf_")):
        return "ja"
    if v.startswith(("zm_", "zf_")):
        return "cmn"
    if v.startswith(("em_", "ef_")):
        return "es"
    if v.startswith(("fm_", "ff_")):
        return "fr-fr"
    if v.startswith(("im_", "if_")):
        return "it"
    if v.startswith(("pm_", "pf_")):
        return "pt-br"
    return "en-gb"


def rate_to_speed(rate: int) -> float:
    clamped = max(0, min(100, int(rate)))
    # 0 -> 0.75x, 50 -> 1.0x, 100 -> 1.35x
    if clamped <= 50:
        return round(0.75 + (clamped / 50.0) * 0.25, 3)
    return round(1.0 + ((clamped - 50) / 50.0) * 0.35, 3)


def select_playback_cmd(sample_rate: int = 24000) -> list[str] | None:
    sr = str(sample_rate)
    if shutil.which("pw-cat"):
        return ["pw-cat", "--playback", "--rate", sr, "--channels", "1", "--format", "s16", "--raw", "-"]
    if shutil.which("paplay"):
        return ["paplay", f"--rate={sr}", "--channels=1", "--format=s16le", "--raw"]
    if shutil.which("aplay"):
        return ["aplay", "-q", "-t", "raw", "-f", "S16_LE", "-c", "1", "-r", sr, "-"]
    return None


def _system_tts_cmd(text: str, rate: int) -> list[str] | None:
    clamped = max(0, min(100, int(rate)))
    if shutil.which("spd-say"):
        spd_rate = str(clamped - 50)
        return ["spd-say", "-w", "-l", "en", "-r", spd_rate, "--", text]
    if shutil.which("espeak-ng"):
        wpm = str(130 + clamped * 12 // 10)
        return ["espeak-ng", "-s", wpm, "--", text]
    return None


def load_kokoro(directory: Path | None = None) -> Any | None:
    files = find_model_files(directory)
    if files is None:
        return None
    model_path, voices_path = files
    try:
        import onnxruntime as ort
        from kokoro_onnx import Kokoro
    except Exception:
        return None
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = max(2, min(4, os.cpu_count() or 4))
    opts.inter_op_num_threads = 1
    session = ort.InferenceSession(
        str(model_path),
        sess_options=opts,
        providers=["CPUExecutionProvider"],
    )
    return Kokoro.from_session(session, str(voices_path))


def status_dict(directory: Path | None = None) -> dict[str, Any]:
    d = directory or model_dir()
    files = find_model_files(d)
    has_pkg = False
    try:
        import kokoro_onnx  # noqa: F401

        has_pkg = True
    except Exception:
        has_pkg = False
    return {
        "engine": "kokoro" if (files is not None and has_pkg) else "system",
        "kokoro_installed": has_pkg,
        "model_dir": str(d),
        "model_ready": files is not None,
        "model_file": str(files[0]) if files else None,
        "default_voice": DEFAULT_VOICE,
        "voices": [{"id": vid, "label": label, "lang": lang} for vid, label, lang in VOICE_PRESETS],
    }


def _float32_to_pcm16(samples: Any) -> bytes:
    import numpy as np

    clipped = np.clip(samples, -1.0, 1.0)
    return (clipped * 32767.0).astype("<i2").tobytes()


class SpeechWorker:
    """Persistent interruptible TTS worker speaking via Kokoro ONNX or system fallback."""

    def __init__(self, emit: Any | None = None, directory: Path | None = None) -> None:
        self._emit = emit or self._emit_stdout
        self._kokoro = load_kokoro(directory)
        self._available_voices: set[str] = set(self._kokoro.get_voices()) if self._kokoro is not None else set()
        self._lock = threading.Lock()
        self._gen = 0
        self._proc: subprocess.Popen[bytes] | None = None
        self._thread: threading.Thread | None = None
        self._speaking = False

    @property
    def engine(self) -> str:
        return "kokoro" if self._kokoro is not None else "system"

    @staticmethod
    def _emit_stdout(payload: dict[str, Any]) -> None:
        sys.stdout.write(json.dumps(payload, separators=(",", ":")) + "\n")
        sys.stdout.flush()

    def _set_speaking(self, active: bool) -> None:
        with self._lock:
            if self._speaking == active:
                return
            self._speaking = active
        self._emit({"event": "speaking", "active": active})

    def stop(self) -> None:
        with self._lock:
            self._gen += 1
            proc = self._proc
            self._proc = None
        if proc is not None:
            try:
                proc.kill()
            except Exception:
                pass
            try:
                proc.wait(timeout=1.0)
            except Exception:
                pass
        self._set_speaking(False)

    def speak(self, text: str, voice: str = DEFAULT_VOICE, rate: int = 50) -> None:
        cleaned = " ".join(text.strip().split())
        if not cleaned:
            return
        cleaned = cleaned[:480]
        self.stop()
        with self._lock:
            gen = self._gen
        t = threading.Thread(
            target=self._run_utterance,
            args=(gen, cleaned, voice or DEFAULT_VOICE, rate),
            daemon=True,
        )
        self._thread = t
        t.start()

    def _is_cancelled(self, gen: int) -> bool:
        with self._lock:
            return self._gen != gen

    def _run_utterance(self, gen: int, text: str, voice: str, rate: int) -> None:
        self._set_speaking(True)
        try:
            use_kokoro = self._kokoro is not None and voice.strip().lower() != "system"
            if use_kokoro:
                resolved_voice = voice.strip()
                if self._available_voices and resolved_voice not in self._available_voices:
                    resolved_voice = DEFAULT_VOICE if DEFAULT_VOICE in self._available_voices else next(iter(self._available_voices))
                ok = self._speak_kokoro(gen, text, resolved_voice, rate)
                if ok or self._is_cancelled(gen):
                    return
            self._speak_system(gen, text, rate)
        finally:
            if not self._is_cancelled(gen):
                self._set_speaking(False)

    def _speak_kokoro(self, gen: int, text: str, voice: str, rate: int) -> bool:
        play_cmd = select_playback_cmd(24000)
        if play_cmd is None or self._kokoro is None:
            return False
        speed = rate_to_speed(rate)
        lang = lang_for_voice(voice)
        proc: subprocess.Popen[bytes] | None = None

        async def _stream() -> bool:
            nonlocal proc
            async for samples, sr in self._kokoro.create_stream(
                text,
                voice=voice,
                speed=speed,
                lang=lang,
            ):
                if self._is_cancelled(gen):
                    return False
                if proc is None:
                    cmd = select_playback_cmd(sr) or play_cmd
                    proc = subprocess.Popen(
                        cmd,
                        stdin=subprocess.PIPE,
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                    )
                    with self._lock:
                        if self._gen != gen:
                            try:
                                proc.kill()
                            except Exception:
                                pass
                            return False
                        self._proc = proc
                pcm = _float32_to_pcm16(samples)
                if proc.stdin is not None:
                    try:
                        proc.stdin.write(pcm)
                        proc.stdin.flush()
                    except BrokenPipeError:
                        return False
            return True

        try:
            completed = asyncio.run(_stream())
        except Exception:
            completed = False

        if proc is not None:
            if proc.stdin is not None:
                try:
                    proc.stdin.close()
                except Exception:
                    pass
            if self._is_cancelled(gen):
                try:
                    proc.kill()
                except Exception:
                    pass
            try:
                proc.wait(timeout=30.0)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass
            with self._lock:
                if self._proc is proc:
                    self._proc = None
        return completed

    def _speak_system(self, gen: int, text: str, rate: int) -> None:
        cmd = _system_tts_cmd(text, rate)
        if cmd is None or self._is_cancelled(gen):
            return
        proc = subprocess.Popen(
            cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        with self._lock:
            if self._gen != gen:
                try:
                    proc.kill()
                except Exception:
                    pass
                return
            self._proc = proc
        try:
            proc.wait(timeout=30.0)
        except Exception:
            try:
                proc.kill()
            except Exception:
                pass
        with self._lock:
            if self._proc is proc:
                self._proc = None


def run_daemon() -> int:
    worker = SpeechWorker()
    worker._emit({"event": "ready", "engine": worker.engine})
    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        cmd = str(msg.get("cmd", "")).lower()
        if cmd == "speak":
            worker.speak(
                str(msg.get("text", "")),
                voice=str(msg.get("voice") or DEFAULT_VOICE),
                rate=int(msg.get("rate", 50)),
            )
        elif cmd == "stop":
            worker.stop()
        elif cmd == "quit":
            worker.stop()
            break
    worker.stop()
    return 0


def speak_once(text: str, voice: str = DEFAULT_VOICE, rate: int = 50) -> int:
    worker = SpeechWorker(emit=lambda _payload: None)
    worker._run_utterance(0, text.strip()[:480], voice or DEFAULT_VOICE, rate)
    return 0


def main(argv: list[str] | None = None) -> int:
    import argparse

    p = argparse.ArgumentParser(prog="freefall tts", description="Freefall local neural TTS (Kokoro ONNX)")
    p.add_argument("--daemon", action="store_true", help="run persistent JSON stdin/stdout speech worker")
    p.add_argument("--status", action="store_true", help="print TTS engine status as JSON")
    p.add_argument("--list-voices", action="store_true", help="list available voice presets")
    p.add_argument("--voice", default=DEFAULT_VOICE, help=f"voice preset id (default: {DEFAULT_VOICE})")
    p.add_argument("--rate", type=int, default=50, help="speech rate 0..100 (default: 50)")
    p.add_argument("text", nargs="*", help="text to speak (one-shot mode)")
    args = p.parse_args(argv)

    if args.status:
        print(json.dumps(status_dict(), indent=2))
        return 0
    if args.list_voices:
        for vid, label, lang in VOICE_PRESETS:
            print(f"{vid}\t{lang}\t{label}")
        return 0
    if args.daemon:
        return run_daemon()
    spoken = " ".join(args.text).strip()
    if not spoken:
        p.print_help()
        return 1
    return speak_once(spoken, voice=args.voice, rate=args.rate)


if __name__ == "__main__":
    raise SystemExit(main())
