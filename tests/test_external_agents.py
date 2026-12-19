"""Tests for external-agent access: multi-port MCP bridge, HTTP REST + OpenAPI
+ xAI Grok/OpenAI tool-calling gateway, Bearer auth, `freefall call`, and
`freefall integrate` (Cursor, Antigravity, Hermes).
"""

from __future__ import annotations

import asyncio
import json
from pathlib import Path

import pytest
from starlette.testclient import TestClient

from freefall import audit
from freefall.integrate import (
    HERMES_SKILL_MD,
    apply_integrations,
    install_hermes,
    install_json_mcp,
    render_snippets,
)
from freefall.mcp import Bridge, build
from freefall.mcp.rest import OPENAI_GROK_TOOLS, openapi_spec


class FakeBridge:
    def __init__(self):
        self.calls: list[tuple[str, dict]] = []
        self.mode = "dry-run"
        self.tasks = [{"id": 7, "title": "Check inbox", "state": "done", "outcome": "completed", "notes": []}]

    async def health(self) -> dict:
        return {"connected": True, "brain_port": 8765, "desktop_session": True, "tasks": self.tasks}

    async def call(self, op: str, **args):
        self.calls.append((op, args))
        if op == "observe":
            return {"jpeg": "AAAA", "seq": 42, "label": "Listening", "mode": self.mode, "tasks": self.tasks}
        if op == "tasks":
            return self.tasks
        if op == "task_status":
            if args["id"] == 7:
                return self.tasks[0]
            raise ValueError("unknown task: not started in this app session")
        if op == "run_task":
            return {"task_id": 8, "mode": args.get("mode") or self.mode, "text": args["text"]}
        if op == "act":
            return [f"ok: {line}" for line in args["lines"]]
        if op == "decide":
            return [{"name": q["name"], "answer": True} for q in args["questions"]]
        if op == "set_mode":
            self.mode = args["mode"]
            return {"mode": self.mode}
        if op == "stop":
            return {"stopped": True}
        if op == "say":
            return {"said": args["text"]}
        raise ValueError(f"unknown op: {op}")

    async def close(self):
        pass


def test_http_rest_and_grok_tools_enforce_bearer_auth(monkeypatch):
    token = "a" * 40
    monkeypatch.setenv("FREEFALL_MCP_TOKEN", token)
    bridge = FakeBridge()
    app = build(bridge, "127.0.0.1", 8766, http=True).streamable_http_app()
    client = TestClient(app)

    # Missing or wrong Bearer token is rejected with 401 across every route.
    assert client.get("/api/v1/health").status_code == 401
    assert client.get("/api/v1/tools", headers={"Authorization": "Bearer wrong"}).status_code == 401
    assert client.post("/api/v1/tasks", json={"text": "hi"}).status_code == 401

    headers = {"Authorization": f"Bearer {token}"}

    r = client.get("/api/v1/health", headers=headers)
    assert r.status_code == 200
    assert r.json()["connected"] is True

    r = client.get("/api/v1/observe", headers=headers)
    assert r.status_code == 200
    body = r.json()
    assert body["seq"] == 42
    assert body["jpeg_base64"] == "AAAA"

    r = client.post("/api/v1/tasks", json={"text": "Open Firefox", "mode": "guide"}, headers=headers)
    assert r.status_code == 200
    assert r.json()["task_id"] == 8

    r = client.get("/api/v1/tasks/7", headers=headers)
    assert r.status_code == 200
    assert r.json()["outcome"] == "completed"

    assert client.get("/api/v1/tasks/999", headers=headers).status_code == 404

    r = client.post("/api/v1/act", json={"lines": ["click 100 200", 'type "hello"']}, headers=headers)
    assert r.status_code == 200
    assert r.json()["results"] == ["ok: click 100 200", 'ok: type "hello"']

    r = client.post("/api/v1/mode", json={"mode": "guide"}, headers=headers)
    assert r.status_code == 200
    assert r.json()["mode"] == "guide"

    r = client.post("/api/v1/stop", headers=headers)
    assert r.status_code == 200
    assert r.json()["stopped"] is True

    r = client.post(
        "/api/v1/say",
        json={"text": "Finished opening Downloads."},
        headers={**headers, "X-Freefall-Client": "Grok"},
    )
    assert r.status_code == 200
    assert r.json()["said"] == "Finished opening Downloads."
    assert bridge.calls[-1] == ("say", {"text": "Finished opening Downloads.", "_client": "Grok"})

    r = client.get("/api/v1/audit", headers=headers)
    assert r.status_code == 200
    assert "clients" in r.json() and "events" in r.json()

    # OpenAI / xAI Grok tool-calling definitions & OpenAPI 3.1 spec.
    r = client.get("/api/v1/tools", headers=headers)
    assert r.status_code == 200
    tool_names = {t["function"]["name"] for t in r.json()["tools"]}
    assert {
        "freefall_health",
        "freefall_observe",
        "freefall_run_task",
        "freefall_act",
        "freefall_say",
        "freefall_stop",
    } <= tool_names

    r = client.get("/openapi.json", headers=headers)
    assert r.status_code == 200
    spec = r.json()
    assert spec["openapi"] == "3.1.0"
    assert "/api/v1/tasks" in spec["paths"]
    assert "/api/v1/act" in spec["paths"]


def test_bridge_candidate_ports_honors_env_or_scans_range(monkeypatch):
    monkeypatch.delenv("FREEFALL_PORT", raising=False)
    assert Bridge.candidate_ports() == list(range(8765, 8776))

    monkeypatch.setenv("FREEFALL_PORT", "8770")
    assert Bridge.candidate_ports() == [8770]


def test_integrate_cursor_antigravity_hermes_preserves_existing_and_is_idempotent(tmp_path: Path):
    cursor_cfg = tmp_path / ".cursor" / "mcp.json"
    cursor_cfg.parent.mkdir(parents=True)
    cursor_cfg.write_text(json.dumps({"mcpServers": {"other": {"command": "/bin/other"}}}), encoding="utf-8")

    ag_cfg = tmp_path / ".gemini" / "antigravity" / "mcp_config.json"
    ag_cfg.parent.mkdir(parents=True)
    ag_cfg.write_text(json.dumps({"mcpServers": {"cbm": {"command": "/bin/cbm"}}}), encoding="utf-8")

    ag_cli_cfg = tmp_path / ".gemini" / "config" / "mcp_config.json"
    ag_cli_cfg.parent.mkdir(parents=True)
    ag_cli_cfg.write_text(json.dumps({"mcpServers": {"cbm": {"command": "/bin/cbm"}}}), encoding="utf-8")

    hermes_cfg = tmp_path / ".hermes" / "config.yaml"
    hermes_cfg.parent.mkdir(parents=True)
    hermes_cfg.write_text(
        "model:\n  default: demo\nmcp_servers:\n  cbm:\n    command: /bin/cbm\n    enabled: true\n",
        encoding="utf-8",
    )

    bin_path = "/opt/freefall/.venv/bin/freefall"
    res1 = apply_integrations(home=tmp_path, freefall_bin=bin_path)
    assert set(res1.keys()) == {"cursor", "antigravity", "antigravity-cli", "hermes"}
    assert all(v["changed"] for v in res1.values())

    # Existing entries preserved in Cursor & Antigravity.
    c_data = json.loads(cursor_cfg.read_text(encoding="utf-8"))
    assert c_data["mcpServers"]["other"] == {"command": "/bin/other"}
    assert c_data["mcpServers"]["freefall"] == {"command": bin_path, "args": ["mcp", "--client", "Cursor"]}

    a_data = json.loads(ag_cfg.read_text(encoding="utf-8"))
    assert a_data["mcpServers"]["cbm"] == {"command": "/bin/cbm"}
    assert a_data["mcpServers"]["freefall"] == {"command": bin_path, "args": ["mcp", "--client", "Antigravity"]}

    ac_data = json.loads(ag_cli_cfg.read_text(encoding="utf-8"))
    assert ac_data["mcpServers"]["cbm"] == {"command": "/bin/cbm"}
    assert ac_data["mcpServers"]["freefall"] == {"command": bin_path, "args": ["mcp", "--client", "Antigravity"]}

    # Existing Hermes config preserved + skill installed.
    h_text = hermes_cfg.read_text(encoding="utf-8")
    assert "command: /bin/cbm" in h_text
    assert f'command: "{bin_path}"' in h_text
    assert '"Hermes"' in h_text
    assert (tmp_path / ".hermes" / "skills" / "freefall" / "SKILL.md").read_text(encoding="utf-8") == HERMES_SKILL_MD

    # Running a second time is completely idempotent (zero changes, no extra backups).
    res2 = apply_integrations(home=tmp_path, freefall_bin=bin_path)
    assert not any(v["changed"] for v in res2.values())


def test_audit_log_tracks_multiple_clients(tmp_path: Path):
    log_path = tmp_path / "audit.jsonl"
    audit.record_event(client="Cursor", op="observe", detail="", ok=True, path=log_path)
    audit.record_event(client="Hermes", op="act", detail="click 100 200", mode="drive", ok=True, path=log_path)
    audit.record_event(client="Hermes", op="say", detail="Done", mode="drive", ok=True, path=log_path)
    audit.record_event(client="Grok", op="run_task", detail="check inbox", mode="dry-run", ok=False, error="denied", path=log_path)

    events = audit.recent_events(limit=10, path=log_path)
    assert len(events) == 4
    assert events[0]["client"] == "Grok"
    assert events[0]["ok"] is False

    summary = {row["client"]: row for row in audit.summarize_clients(path=log_path)}
    assert summary["Hermes"]["calls"] == 2
    assert summary["Cursor"]["calls"] == 1
    assert summary["Grok"]["last_ok"] is False


def test_render_snippets_mentions_cursor_antigravity_hermes_grok():
    text = render_snippets("/opt/freefall/.venv/bin/freefall")
    for needle in ("Cursor", "Antigravity", "Hermes", "Grok", "/api/v1/tools", "freefall call"):
        assert needle in text
    assert len(OPENAI_GROK_TOOLS) >= 8
    assert "/api/v1/observe" in openapi_spec()["paths"]
