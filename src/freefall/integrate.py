"""Integrations for external AI tools (Cursor, Antigravity, Hermes, Grok,
Claude Code, Codex, and any HTTP/CLI agent) plus the `freefall call` CLI bridge.
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import shutil
import sys
import time
from pathlib import Path

HERMES_SKILL_MD = """---
name: freefall
description: Control the local desktop safely via Freefall (observe screen, run natural-language GUI tasks, execute validated clicks/keys/open commands, or ask screen questions).
---

# Freefall Desktop Control

Use the `freefall` MCP server (or `freefall call ...` CLI) to observe and act on the user's desktop safely through Freefall's mode gate and safety gate.

## Prerequisites
- The Freefall desktop app (`freefall-linux-app` on Linux, `Freefall.app` on macOS) must be running so the screen stream and input executor are connected.
- Always check `freefall_health` first if unsure whether the desktop app is connected.

## Available Tools
- `freefall_health()` — check whether the desktop app and brain are connected and see active tasks.
- `freefall_observe()` — capture the current screen JPEG, active mode, label, and task list.
- `freefall_run_task(text, mode?)` — run a natural-language task (e.g. `"Open Firefox and go to github.com"`). Poll `freefall_task_status(id)` until `state` is `"done"` or `"stopped"`.
- `freefall_task_status(id)` — check status, notes, and outcome (`"completed"`, `"needs_input"`, `"stopped"`, or `null`).
- `freefall_tasks()` — list all tasks in the current session.
- `freefall_act(lines)` — execute validated command lines (`click X Y`, `double X Y`, `type "text"`, `press ctrl+t`, `scroll X Y DX DY`, `open "Firefox"`, `wait 500`). Coordinates are screenshot JPEG pixels.
- `freefall_decide(questions)` — ask predicate/choice/score questions about the screen without acting.
- `freefall_set_mode(mode)` — switch mode while idle (`dry-run`, `background`, `guide`, `drive`).
- `freefall_stop()` — immediately stop any running task and pending actions.
- `freefall_say(text)` — speak a concise completion report aloud via Freefall's voice and show it in the Answer card.

## Recommended Workflow in Hermes
- **Direct visual control (fastest & most reliable):** Call `freefall_observe()` (returns the saved 1920x1080 screenshot path), inspect it with `vision_analyze` to find exact pixel `(x, y)` coordinates, then execute clicks/typing/scrolling with `freefall_act(lines)`.
- **Delegated natural-language tasks:** Call `freefall_run_task(text, mode?)` and poll `freefall_task_status(id)` to let Freefall's own vision brain plan and execute multi-step tasks. Avoid putting words like `"delete"` or `"reply"` in read-only prompts (they trigger Freefall's confirmation gate).
- Do **not** call `freefall_point` unless `FREEFALL_POINTER` (Dexter) is configured.

## Safety Rules
- `dry-run` plans without clicking or typing; `guide` annotates on screen without acting; `background` acts via accessibility; `drive` requires explicit opt-in consent in the Freefall desktop app.
- Risky actions (sending messages/emails, deleting, payments, credentials) pause for user confirmation in the Freefall app.
- Pressing `Esc` twice stops everything immediately.
"""


def resolve_freefall_bin() -> str:
    """Return the absolute path to the `freefall` executable in this environment."""
    # Prefer the active venv's bin/freefall without dereferencing the python symlink.
    for base in (Path(os.path.abspath(sys.executable)).parent, Path(sys.prefix) / "bin"):
        candidate = base / "freefall"
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    if sys.argv and sys.argv[0]:
        argv0 = Path(os.path.abspath(sys.argv[0]))
        if argv0.name == "freefall" and argv0.is_file() and os.access(argv0, os.X_OK):
            return str(argv0)
    found = shutil.which("freefall")
    if found:
        return os.path.abspath(found)
    return str(Path(os.path.abspath(sys.executable)).parent / "freefall")


def _backup_file(path: Path) -> Path | None:
    if not path.exists():
        return None
    stamp = time.strftime("%Y%m%dT%H%M%S")
    backup = path.with_name(f"{path.name}.bak-freefall-{stamp}")
    shutil.copy2(path, backup)
    return backup


def _write_json_preserving_mode(path: Path, data: dict) -> None:
    mode = path.stat().st_mode & 0o777 if path.exists() else 0o600
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.freefall.tmp")
    tmp.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    os.chmod(tmp, mode)
    tmp.replace(path)


def install_json_mcp(
    path: Path,
    freefall_bin: str,
    *,
    server_name: str = "freefall",
    client_label: str | None = None,
) -> dict:
    """Idempotently register `freefall mcp` in a JSON `mcpServers` config (Cursor, Antigravity)."""
    existing: dict = {}
    if path.exists():
        raw = path.read_text(encoding="utf-8").strip()
        if raw:
            existing = json.loads(raw)
            if not isinstance(existing, dict):
                raise ValueError(f"{path} must contain a JSON object")
    servers = existing.setdefault("mcpServers", {})
    if not isinstance(servers, dict):
        raise ValueError(f"{path} has a non-object mcpServers field")
    args = ["mcp", "--client", client_label] if client_label else ["mcp"]
    desired = {"command": freefall_bin, "args": args}
    if servers.get(server_name) == desired:
        return {"path": str(path), "changed": False, "backup": None}
    backup = _backup_file(path)
    servers[server_name] = desired
    _write_json_preserving_mode(path, existing)
    return {"path": str(path), "changed": True, "backup": str(backup) if backup else None}


def _upsert_hermes_yaml(raw: str, server_name: str, freefall_bin: str, client_label: str = "Hermes") -> tuple[str, bool]:
    """Insert or update `mcp_servers.<server_name>` in a YAML file with zero external deps."""
    entry_lines = [
        f"  {server_name}:",
        f'    command: "{freefall_bin}"',
        "    args:",
        '      - "mcp"',
        '      - "--client"',
        f'      - "{client_label}"',
        "    enabled: true",
    ]
    lines = raw.splitlines()
    # Find top-level `mcp_servers:` key
    sec_start = None
    for i, line in enumerate(lines):
        if line.rstrip() == "mcp_servers:" or line.startswith("mcp_servers: "):
            sec_start = i
            break

    if sec_start is None:
        out = list(lines)
        if out and out[-1].strip():
            out.append("")
        out.append("mcp_servers:")
        out.extend(entry_lines)
        new_text = "\n".join(out) + "\n"
        return new_text, new_text != raw

    # Handle inline empty `mcp_servers: {}`
    if lines[sec_start].strip() in ("mcp_servers: {}", "mcp_servers: null", "mcp_servers: ~"):
        out = lines[:sec_start] + ["mcp_servers:"] + entry_lines + lines[sec_start + 1 :]
        new_text = "\n".join(out) + "\n"
        return new_text, new_text != raw

    # Find end of `mcp_servers:` block (next non-empty, non-comment top-level line)
    sec_end = len(lines)
    for i in range(sec_start + 1, len(lines)):
        s = lines[i]
        if s.strip() and not s.startswith((" ", "\t", "#")):
            sec_end = i
            break

    # Check if `  <server_name>:` already exists inside [sec_start+1, sec_end)
    key_prefix = f"  {server_name}:"
    sub_start = None
    for i in range(sec_start + 1, sec_end):
        if lines[i].rstrip() == key_prefix or lines[i].startswith(key_prefix + " "):
            sub_start = i
            break

    if sub_start is not None:
        sub_end = sec_end
        for i in range(sub_start + 1, sec_end):
            s = lines[i]
            if s.strip() and not s.startswith(("    ", "\t", "#")):
                sub_end = i
                break
        if lines[sub_start:sub_end] == entry_lines:
            return raw, False
        out = lines[:sub_start] + entry_lines + lines[sub_end:]
    else:
        insert_at = sec_end
        while insert_at > sec_start + 1 and not lines[insert_at - 1].strip():
            insert_at -= 1
        out = lines[:insert_at] + entry_lines + lines[insert_at:]

    new_text = "\n".join(out) + "\n"
    return new_text, new_text != raw


def install_hermes(home: Path, freefall_bin: str, *, server_name: str = "freefall") -> dict:
    """Idempotently register `freefall mcp` in ~/.hermes/config.yaml + Hermes skill."""
    hermes_dir = home / ".hermes"
    cfg_path = hermes_dir / "config.yaml"
    raw = cfg_path.read_text(encoding="utf-8") if cfg_path.exists() else ""
    new_text, cfg_changed = _upsert_hermes_yaml(raw, server_name, freefall_bin)
    backup = None
    if cfg_changed:
        backup = _backup_file(cfg_path)
        mode = cfg_path.stat().st_mode & 0o777 if cfg_path.exists() else 0o600
        cfg_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = cfg_path.with_name(f".{cfg_path.name}.freefall.tmp")
        tmp.write_text(new_text, encoding="utf-8")
        os.chmod(tmp, mode)
        tmp.replace(cfg_path)

    skill_path = hermes_dir / "skills" / "freefall" / "SKILL.md"
    skill_changed = (not skill_path.exists()) or (skill_path.read_text(encoding="utf-8") != HERMES_SKILL_MD)
    if skill_changed:
        skill_path.parent.mkdir(parents=True, exist_ok=True)
        skill_path.write_text(HERMES_SKILL_MD, encoding="utf-8")

    return {
        "path": str(cfg_path),
        "skill_path": str(skill_path),
        "changed": cfg_changed or skill_changed,
        "backup": str(backup) if backup else None,
    }


def apply_integrations(
    targets: list[str] | None = None,
    *,
    home: Path | None = None,
    freefall_bin: str | None = None,
) -> dict[str, dict]:
    """Install Freefall MCP configs into requested (or auto-detected) tools."""
    home = home or Path.home()
    bin_path = freefall_bin or resolve_freefall_bin()
    all_targets = {
        "cursor": home / ".cursor",
        "antigravity": home / ".gemini" / "antigravity",
        "antigravity-cli": home / ".gemini" / "config",
        "hermes": home / ".hermes",
    }
    chosen = targets or [name for name, root in all_targets.items() if root.exists()]
    results: dict[str, dict] = {}
    for name in chosen:
        if name == "cursor":
            results["cursor"] = install_json_mcp(
                home / ".cursor" / "mcp.json", bin_path, client_label="Cursor"
            )
        elif name == "antigravity":
            results["antigravity"] = install_json_mcp(
                home / ".gemini" / "antigravity" / "mcp_config.json",
                bin_path,
                client_label="Antigravity",
            )
            if (home / ".gemini" / "config").exists() and "antigravity-cli" not in chosen:
                results["antigravity-cli"] = install_json_mcp(
                    home / ".gemini" / "config" / "mcp_config.json",
                    bin_path,
                    client_label="Antigravity",
                )
        elif name == "antigravity-cli":
            results["antigravity-cli"] = install_json_mcp(
                home / ".gemini" / "config" / "mcp_config.json",
                bin_path,
                client_label="Antigravity",
            )
        elif name == "hermes":
            results["hermes"] = install_hermes(home, bin_path)
        else:
            raise ValueError(
                f"unknown integration target: {name} (expected cursor, antigravity, antigravity-cli, hermes)"
            )
    return results


def render_snippets(freefall_bin: str | None = None) -> str:
    bin_path = freefall_bin or resolve_freefall_bin()
    return f"""# Freefall External Tool Integrations

## 1. Cursor (~/.cursor/mcp.json) & Antigravity (~/.gemini/antigravity/mcp_config.json & ~/.gemini/config/mcp_config.json)
{{
  "mcpServers": {{
    "freefall": {{
      "command": "{bin_path}",
      "args": ["mcp"]
    }}
  }}
}}

## 2. Hermes (~/.hermes/config.yaml)
mcp_servers:
  freefall:
    command: "{bin_path}"
    args: ["mcp"]
    enabled: true

## 3. Grok (xAI API) / OpenAI-compatible Agents / Any HTTP Tool
# Start the local authenticated HTTP MCP + REST + OpenAPI gateway:
export FREEFALL_MCP_TOKEN="$(openssl rand -hex 32)"
{bin_path} api --http 127.0.0.1:8766

# Endpoints (all require `Authorization: Bearer $FREEFALL_MCP_TOKEN`):
#   POST http://127.0.0.1:8766/mcp            (Streamable HTTP MCP)
#   GET  http://127.0.0.1:8766/api/v1/health  (Desktop connection status)
#   GET  http://127.0.0.1:8766/api/v1/observe (Screenshot JPEG base64 + mode + tasks)
#   POST http://127.0.0.1:8766/api/v1/tasks   ({{"text": "Open Firefox", "mode": "drive"}})
#   GET  http://127.0.0.1:8766/api/v1/tasks/{{id}}
#   POST http://127.0.0.1:8766/api/v1/act     ({{"lines": ["click 640 320", "type \\"hello\\""]}})
#   POST http://127.0.0.1:8766/api/v1/mode    ({{"mode": "guide"}})
#   POST http://127.0.0.1:8766/api/v1/stop
#   GET  http://127.0.0.1:8766/api/v1/tools   (xAI Grok / OpenAI function-calling tool schema)
#   GET  http://127.0.0.1:8766/openapi.json   (OpenAPI 3.1 spec)

## 4. Any Shell-Capable Agent / Script (Grok CLI, Hermes, Bash, Cron)
{bin_path} call health
{bin_path} call observe --save /tmp/screen.jpg
{bin_path} call run "Open Firefox and go to github.com" --wait
{bin_path} call act 'click 640 320' 'type "hello"'
{bin_path} call stop
"""


async def _run_call_async(args) -> int:
    from .mcp import Bridge

    client_name = getattr(args, "client", None) or "CLI"
    bridge = Bridge(client_name=client_name)
    try:
        op = args.call_op
        if op == "health":
            res = await bridge.health()
        elif op == "observe":
            data = await bridge.call("observe")
            jpeg = data.pop("jpeg", None)
            if getattr(args, "save", None) and jpeg:
                out = Path(args.save)
                out.parent.mkdir(parents=True, exist_ok=True)
                out.write_bytes(base64.b64decode(jpeg))
                data["saved_jpeg"] = str(out)
            elif jpeg:
                data["jpeg_bytes"] = len(base64.b64decode(jpeg))
            res = data
        elif op == "tasks":
            res = await bridge.call("tasks")
        elif op == "status":
            res = await bridge.call("task_status", id=int(args.task_id))
        elif op == "mode":
            kwargs = {"mode": args.mode}
            if getattr(args, "target_app", None) is not None:
                kwargs["target_app"] = args.target_app
            res = await bridge.call("set_mode", **kwargs)
        elif op == "stop":
            res = await bridge.call("stop")
        elif op == "say":
            res = await bridge.call("say", text=args.text)
        elif op == "act":
            res = {"results": await bridge.call("act", lines=list(args.lines))}
        elif op == "run":
            started = await bridge.call(
                "run_task",
                text=args.text,
                mode=getattr(args, "mode", None),
                provider=getattr(args, "provider", None),
                decider=getattr(args, "decider", None),
            )
            if getattr(args, "wait", False) and isinstance(started, dict) and "task_id" in started:
                tid = int(started["task_id"])
                deadline = time.monotonic() + max(1.0, float(getattr(args, "timeout", 120)))
                res = started
                while time.monotonic() < deadline:
                    st = await bridge.call("task_status", id=tid)
                    res = st
                    if st.get("state") in ("done", "stopped") or st.get("outcome") is not None:
                        break
                    await asyncio.sleep(0.35)
            else:
                res = started
        else:
            raise ValueError(f"unknown call op: {op}")
        print(json.dumps(res, indent=2))
        return 0
    except Exception as exc:
        print(json.dumps({"error": str(exc)}), file=sys.stderr)
        return 1
    finally:
        await bridge.close()


def run_call(args) -> int:
    return asyncio.run(_run_call_async(args))
