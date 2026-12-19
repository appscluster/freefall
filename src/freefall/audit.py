"""Local caller audit log (`~/.local/share/freefall/audit.jsonl`) so the user can
see exactly WHO is using Freefall (Voice, Desktop, Cursor, Antigravity, Hermes,
Grok, CLI, or custom HTTP clients), WHEN, and WHAT actions they ran.

Never logs API keys, Bearer tokens, or raw screenshot image bytes.
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path


def audit_path() -> Path:
    xdg = os.environ.get("XDG_DATA_HOME", "").strip()
    base = Path(xdg) if xdg else Path.home() / ".local" / "share"
    return base / "freefall" / "audit.jsonl"


def _ensure_private_parent(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if os.name == "posix":
        try:
            os.chmod(path.parent, 0o700)
        except OSError:
            pass


def record_event(
    *,
    client: str,
    op: str,
    detail: str = "",
    mode: str | None = None,
    ok: bool = True,
    error: str | None = None,
    path: Path | None = None,
) -> dict:
    """Append one compact JSONL audit event (0600 permissions)."""
    target = path or audit_path()
    entry = {
        "ts": round(time.time(), 3),
        "time": time.strftime("%Y-%m-%d %H:%M:%S", time.localtime()),
        "client": (client or "unknown").strip()[:64],
        "op": op.strip()[:48],
        "mode": mode,
        "detail": (detail or "")[:240],
        "ok": bool(ok),
    }
    if error:
        entry["error"] = str(error)[:240]
    try:
        _ensure_private_parent(target)
        fd = os.open(str(target), os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
        with os.fdopen(fd, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(entry, ensure_ascii=True) + "\n")
    except OSError:
        pass
    return entry


def recent_events(limit: int = 50, *, path: Path | None = None) -> list[dict]:
    """Return the most recent `limit` audit events, newest first."""
    target = path or audit_path()
    if not target.exists():
        return []
    try:
        lines = target.read_text(encoding="utf-8").splitlines()
    except OSError:
        return []
    out: list[dict] = []
    for raw in reversed(lines):
        s = raw.strip()
        if not s:
            continue
        try:
            obj = json.loads(s)
            if isinstance(obj, dict):
                out.append(obj)
                if len(out) >= limit:
                    break
        except json.JSONDecodeError:
            continue
    return out


def summarize_clients(limit: int = 200, *, path: Path | None = None) -> list[dict]:
    """Aggregate recent audit events by caller identity, sorted by last seen."""
    events = recent_events(limit=limit, path=path)
    by_client: dict[str, dict] = {}
    for ev in events:
        name = str(ev.get("client") or "unknown")
        slot = by_client.get(name)
        if slot is None:
            by_client[name] = {
                "client": name,
                "calls": 1,
                "last_ts": ev.get("ts", 0),
                "last_time": ev.get("time", ""),
                "last_op": ev.get("op", ""),
                "last_detail": ev.get("detail", ""),
                "last_ok": ev.get("ok", True),
            }
        else:
            slot["calls"] += 1
    return sorted(by_client.values(), key=lambda r: r.get("last_ts", 0), reverse=True)
