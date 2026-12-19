"""Freefall MCP tools. The app is the only live input backend."""

import asyncio
import hmac
import json
import os
import sys
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Literal

from mcp.server.fastmcp import FastMCP
from mcp.server.fastmcp.server import Settings
from mcp.types import ImageContent, TextContent
from starlette.responses import Response
from pydantic import BaseModel, Field

from .. import audit
from ..config import load_config
from ..server import Session, socket_path
from .rest import rest_routes

Mode = Literal["dry-run", "background", "drive", "guide"]


class LocalHTTP(FastMCP):
    def __init__(self, *args, bridge=None, **kwargs):
        self._freefall_bridge = bridge
        super().__init__(*args, **kwargs)

    def streamable_http_app(self):
        token = os.environ.get("FREEFALL_MCP_TOKEN", "")
        if len(token) < 32 or not token.isascii() or not token.isprintable() or " " in token:
            raise ValueError("Set FREEFALL_MCP_TOKEN to a random token (32+ printable ASCII characters, no spaces)")
        expected = ("Bearer " + token).encode()
        app = super().streamable_http_app()

        if self._freefall_bridge is not None:
            base_url = f"http://{self.settings.host}:{self.settings.port}"
            for route in rest_routes(self._freefall_bridge, base_url=base_url):
                app.router.routes.append(route)

        def authenticate(next_app):
            async def handle(scope, receive, send):
                if scope["type"] == "http":
                    values = [v for k, v in scope["headers"] if k.lower() == b"authorization"]
                    if len(values) != 1 or not hmac.compare_digest(values[0], expected):
                        return await Response(status_code=401, headers={"WWW-Authenticate": "Bearer"})(
                            scope, receive, send
                        )
                await next_app(scope, receive, send)

            return handle

        app.add_middleware(authenticate)
        return app


class Decision(BaseModel):
    name: str
    kind: Literal["predicate", "choice", "score"]
    instructions: str
    options: list[str] | None = None
    levels: int | None = Field(None, ge=2, le=10)


class Bridge:
    def __init__(self, client_name: str | None = None):
        self.local = None
        self.client_name = (
            client_name
            or os.environ.get("FREEFALL_MCP_CLIENT", "").strip()
            or "MCP"
        )

    async def close(self):
        if self.local:
            await self.local.close()
            self.local = None

    @staticmethod
    async def _open_windows(path):
        """(reader, writer, token) for the brain's loopback control port, or
        None when no brain is running (missing, stale or malformed endpoint)."""
        try:
            endpoint = json.loads(Path(path).read_text(encoding="utf-8"))
            port, token = int(endpoint["port"]), endpoint["token"]
            if not isinstance(token, str):
                return None
            async with asyncio.timeout(5):
                reader, writer = await asyncio.open_connection("127.0.0.1", port, limit=16 << 20)
        except (OSError, ValueError, KeyError, TypeError, TimeoutError):
            return None
        return reader, writer, token

    @staticmethod
    def candidate_ports() -> list[int]:
        raw = os.getenv("FREEFALL_PORT", "").strip()
        if raw:
            try:
                return [int(raw)]
            except ValueError:
                pass
        return list(range(8765, 8776))

    async def _try_control(self, port: int, op: str, args: dict):
        path = socket_path(port)
        conn = None
        if sys.platform == "win32":
            conn = await self._open_windows(path)
        else:
            try:
                reader, writer = await asyncio.open_unix_connection(path, limit=16 << 20)
                conn = reader, writer, None
            except (FileNotFoundError, ConnectionRefusedError, PermissionError, OSError):
                pass
        if conn is None:
            return None
        reader, writer, token = conn
        request = dict(op=op, **args)
        if token is not None:
            request["token"] = token
        try:
            writer.write(json.dumps(request).encode() + b"\n")
            await writer.drain()
            raw = await reader.readline()
            response = json.loads(raw) if raw else {}
        finally:
            writer.close()
        if token is not None and response.get("error") == "unauthorized":
            return None  # endpoint file from an older run
        return response

    async def health(self) -> dict:
        """Check whether a live desktop app + brain session is reachable."""
        for port in self.candidate_ports():
            response = await self._try_control(port, "tasks", {})
            if response is None:
                continue
            if response.get("offline"):
                return {
                    "connected": False,
                    "brain_port": port,
                    "desktop_session": False,
                    "hint": "Brain is running on port %d, waiting for the Freefall desktop app to connect." % port,
                }
            if "value" in response:
                return {
                    "connected": True,
                    "brain_port": port,
                    "desktop_session": True,
                    "tasks": response["value"],
                }
            if "error" in response:
                return {
                    "connected": False,
                    "brain_port": port,
                    "error": response["error"],
                }
        return {
            "connected": False,
            "brain_port": None,
            "desktop_session": False,
            "hint": (
                "No running Freefall desktop app found. Start freefall-linux-app (Linux) or Freefall.app (macOS) "
                "so external tools can observe and act on your desktop."
            ),
        }

    @staticmethod
    def _detail_for(op: str, args: dict) -> str:
        if op == "run_task":
            return str(args.get("text") or "")[:180]
        if op == "act":
            lines = args.get("lines") or []
            return "; ".join(str(x) for x in lines)[:180]
        if op == "set_mode":
            return str(args.get("mode") or "")
        if op == "say":
            return str(args.get("text") or "")[:180]
        if op == "task_status":
            return f"id={args.get('id')}"
        return ""

    async def call(self, op, **args):
        caller = args.pop("_client", None) or self.client_name
        detail = self._detail_for(op, args)
        try:
            for port in self.candidate_ports():
                response = await self._try_control(port, op, args)
                if response is None:
                    continue
                if "error" in response:
                    raise ValueError(response["error"])
                if "value" in response:
                    await self.close()
                    if op not in ("tasks", "task_status"):
                        mode = response["value"].get("mode") if isinstance(response["value"], dict) else args.get("mode")
                        audit.record_event(client=caller, op=op, detail=detail, mode=mode, ok=True)
                    return response["value"]
                if response.get("offline"):
                    break
            if not self.local:
                self.local = Session(load_config())
            try:
                val = await self.local.call(op, **args)
                if op not in ("tasks", "task_status"):
                    audit.record_event(client=caller, op=op, detail=detail, mode=args.get("mode"), ok=True)
                return val
            except Exception as exc:
                if sys.platform.startswith("linux") and op in ("observe", "run_task", "act", "decide", "say"):
                    raise ValueError(
                        f"no running Freefall Linux desktop session found ({exc}). "
                        "Start freefall-linux-app first so MCP/API calls can capture your screen and run actions safely."
                    ) from exc
                raise
        except Exception as exc:
            if op not in ("tasks", "task_status"):
                audit.record_event(client=caller, op=op, detail=detail, mode=args.get("mode"), ok=False, error=str(exc))
            raise


def build(bridge=None, host="127.0.0.1", port=8766, *, http=False):
    bridge = bridge or Bridge()

    @asynccontextmanager
    async def lifespan(server):
        try:
            yield {}
        finally:
            await bridge.close()

    # Resolve the SDK lifespan forward reference before settings validation.
    Settings.model_rebuild()
    if http:
        m = LocalHTTP(
            "freefall",
            bridge=bridge,
            host=host,
            port=port,
            stateless_http=True,
            lifespan=None,
        )
    else:
        m = FastMCP(
            "freefall",
            host=host,
            port=port,
            stateless_http=False,
            lifespan=lifespan,
        )

    @m.tool()
    async def freefall_health() -> dict:
        """Check whether the local Freefall desktop app and brain session are connected."""
        if hasattr(bridge, "health"):
            return await bridge.health()
        tasks = await bridge.call("tasks")
        return {"connected": True, "desktop_session": True, "tasks": tasks}

    @m.tool()
    async def freefall_observe():
        """Return the latest JPEG, frame sequence, mode, label and task states."""
        data = await bridge.call("observe")
        jpeg = data.pop("jpeg")
        return [
            TextContent(type="text", text=json.dumps(data)),
            ImageContent(type="image", data=jpeg, mimeType="image/jpeg"),
        ]

    @m.tool()
    async def freefall_run_task(
        text: str,
        mode: Mode | None = None,
        provider: str | None = None,
        decider: str | None = None,
    ) -> dict:
        """Start a task in `mode`, or in the app's current mode (Background by default; dry-run
        without the app). Poll freefall_task_status with task_id. Drive needs explicit app consent."""
        return await bridge.call("run_task", text=text, mode=mode, provider=provider, decider=decider)

    @m.tool()
    async def freefall_task_status(id: int) -> dict:
        """Look up one task by the numeric task_id freefall_run_task returned, as `id`: its state,
        notes and outcome ("needs_input" when it ended on a question for the user,
        "completed", "stopped", or null while running). Treat the id as an opaque number. After a reconnect, a brain restart
        or an upgrade an earlier id may be unknown; then its outcome is unavailable, so check
        what actually happened before submitting the task again. An unknown id never answers
        for another task."""
        return await bridge.call("task_status", id=id)

    @m.tool()
    async def freefall_tasks() -> list[dict]:
        """List this session's active, queued, done and stopped tasks. Each has `outcome`:
        "needs_input" (done on a question for the user: bring it back to them), "completed",
        "stopped", or null while active or queued."""
        return await bridge.call("tasks")

    @m.tool()
    async def freefall_act(lines: list[str]) -> list[str]:
        """Run validated command lines in order through safety in the current mode. Coordinates are JPEG pixels."""
        return await bridge.call("act", lines=lines)

    @m.tool()
    async def freefall_point(instruction: str) -> list[str]:
        """Hand one short mouse step, e.g. 'Click the "Apply" button', to the pointer lane (Dexter).
        Its clicks, moves and scrolls run through safety in the current mode. Needs FREEFALL_POINTER
        and a client capturing one target app."""
        instruction = instruction.strip()
        if not instruction:
            # Otherwise the empty line reaches the command parser and comes back
            # as "invalid command batch", which names neither the tool nor the argument.
            raise ValueError("point needs an instruction, e.g. 'Click the \"Apply\" button'")
        quoted = instruction.replace("\\", "\\\\").replace('"', '\\"')
        return await bridge.call("act", lines=[f'point "{quoted}"'])

    @m.tool()
    async def freefall_decide(questions: list[Decision]) -> list[dict]:
        """Ask predicate, choice (options) or score (levels) questions about the screen without acting."""
        return await bridge.call("decide", questions=[q.model_dump() for q in questions])

    @m.tool()
    async def freefall_stop() -> dict:
        """Cancel the current task and pending commands. A fresh frame is required to resume."""
        return await bridge.call("stop")

    @m.tool()
    async def freefall_set_mode(mode: Mode, target_app: str | None = None) -> dict:
        """Switch between dry-run, background, guide, and drive while idle. Pass target_app (e.g. 'Google Chrome') when switching to background mode. Drive requires Allow Drive mode enabled in Freefall."""
        kwargs = {"mode": mode}
        if target_app is not None:
            kwargs["target_app"] = target_app
        return await bridge.call("set_mode", **kwargs)

    @m.tool()
    async def freefall_say(text: str) -> dict:
        """Speak a short status update or completion report aloud through the Freefall desktop app and show it in the Answer card."""
        return await bridge.call("say", text=text)

    return m


def run(http, client_name: str | None = None):
    if not http:
        return build(Bridge(client_name=client_name)).run()
    host, port = http.rsplit(":", 1)
    if host != "127.0.0.1":
        raise ValueError("MCP HTTP requires 127.0.0.1")

    async def serve_http():
        # A shared local brain must survive individual stateless HTTP requests.
        bridge = Bridge(client_name=client_name or "HTTP API")
        try:
            await build(bridge, host, int(port), http=True).run_streamable_http_async()
        finally:
            await bridge.close()

    asyncio.run(serve_http())
