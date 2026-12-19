"""Universal JSON REST, OpenAPI 3.1, and xAI Grok / OpenAI function-calling
routes mounted on the loopback Bearer-authenticated Freefall HTTP server.

Every route runs through the exact same Freefall Bridge, Brain, mode gate,
and safety gate as MCP and the desktop app.
"""

from __future__ import annotations

import json
from starlette.requests import Request
from starlette.responses import JSONResponse
from starlette.routing import Route

from .. import audit

OPENAI_GROK_TOOLS: list[dict] = [
    {
        "type": "function",
        "function": {
            "name": "freefall_health",
            "description": "Check whether the local Freefall desktop app and brain session are connected, along with current mode and status.",
            "parameters": {"type": "object", "properties": {}, "additionalProperties": False},
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_observe",
            "description": "Capture the latest screen frame (base64 JPEG), current input mode, status label, and task list.",
            "parameters": {"type": "object", "properties": {}, "additionalProperties": False},
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_run_task",
            "description": "Instruct Freefall to perform a desktop task in natural language (e.g. 'Open Firefox and search GitHub'). Runs through the safety gate in the active or requested mode. Poll freefall_task_status with the returned task_id.",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "Natural-language task instruction."},
                    "mode": {
                        "type": "string",
                        "enum": ["dry-run", "background", "guide", "drive"],
                        "description": "Optional input mode override. Drive requires explicit app consent.",
                    },
                    "provider": {"type": "string", "description": "Optional configured provider spec."},
                    "decider": {"type": "string", "description": "Optional configured decider spec."},
                },
                "required": ["text"],
                "additionalProperties": False,
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_task_status",
            "description": "Check the state, notes, and outcome of a task started by freefall_run_task.",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": {"type": "integer", "description": "Numeric task_id returned by freefall_run_task."}
                },
                "required": ["id"],
                "additionalProperties": False,
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_tasks",
            "description": "List all active, queued, completed, and stopped tasks in the current Freefall session.",
            "parameters": {"type": "object", "properties": {}, "additionalProperties": False},
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_act",
            "description": "Execute validated Freefall command lines in order through the safety gate (e.g. 'click 640 320', 'type \"hello\"', 'press ctrl+t', 'open \"Firefox\"'). Coordinates are screenshot JPEG pixels.",
            "parameters": {
                "type": "object",
                "properties": {
                    "lines": {
                        "type": "array",
                        "items": {"type": "string"},
                        "minItems": 1,
                        "description": "Ordered list of Freefall command grammar lines.",
                    }
                },
                "required": ["lines"],
                "additionalProperties": False,
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_decide",
            "description": "Ask structured predicate, choice, or score questions about the current screen without acting.",
            "parameters": {
                "type": "object",
                "properties": {
                    "questions": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {"type": "string"},
                                "kind": {"type": "string", "enum": ["predicate", "choice", "score"]},
                                "instructions": {"type": "string"},
                                "options": {"type": "array", "items": {"type": "string"}},
                                "levels": {"type": "integer", "minimum": 2, "maximum": 10},
                            },
                            "required": ["name", "kind", "instructions"],
                        },
                    }
                },
                "required": ["questions"],
                "additionalProperties": False,
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_set_mode",
            "description": "Switch the active Freefall input mode while idle ('dry-run', 'background', 'guide', or 'drive'). Optionally pass target_app for background mode.",
            "parameters": {
                "type": "object",
                "properties": {
                    "mode": {"type": "string", "enum": ["dry-run", "background", "guide", "drive"]},
                    "target_app": {"type": "string", "description": "Optional target app name (e.g. 'Google Chrome') for background mode."},
                },
                "required": ["mode"],
                "additionalProperties": False,
            },
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_stop",
            "description": "Immediately cancel the running task and any pending commands.",
            "parameters": {"type": "object", "properties": {}, "additionalProperties": False},
        },
    },
    {
        "type": "function",
        "function": {
            "name": "freefall_say",
            "description": "Speak a short completion report or status update aloud through the Freefall desktop app and display it in the Answer card.",
            "parameters": {
                "type": "object",
                "properties": {
                    "text": {"type": "string", "description": "Concise spoken report (up to 500 chars)."}
                },
                "required": ["text"],
                "additionalProperties": False,
            },
        },
    },
]


def openapi_spec(base_url: str = "http://127.0.0.1:8766") -> dict:
    return {
        "openapi": "3.1.0",
        "info": {
            "title": "Freefall Local Control API",
            "version": "0.3.0",
            "description": (
                "Loopback REST API for instructing Freefall from external AI agents "
                "(Grok, Cursor, Antigravity, Hermes, Claude Code, Codex, or custom scripts). "
                "Protected by Bearer auth (FREEFALL_MCP_TOKEN) and routed through the Freefall safety gate."
            ),
        },
        "servers": [{"url": base_url}],
        "security": [{"bearerAuth": []}],
        "components": {
            "securitySchemes": {
                "bearerAuth": {"type": "http", "scheme": "bearer"},
            }
        },
        "paths": {
            "/api/v1/health": {
                "get": {
                    "operationId": "freefall_health",
                    "summary": "Check running Freefall desktop session status",
                    "responses": {"200": {"description": "Health snapshot"}},
                }
            },
            "/api/v1/observe": {
                "get": {
                    "operationId": "freefall_observe",
                    "summary": "Return latest screen JPEG (base64), mode, label, and tasks",
                    "responses": {"200": {"description": "Screen observation"}},
                }
            },
            "/api/v1/tasks": {
                "get": {
                    "operationId": "freefall_tasks",
                    "summary": "List tasks in the current session",
                    "responses": {"200": {"description": "Task list"}},
                },
                "post": {
                    "operationId": "freefall_run_task",
                    "summary": "Start a natural-language desktop task",
                    "requestBody": {
                        "required": True,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "text": {"type": "string"},
                                        "mode": {
                                            "type": "string",
                                            "enum": ["dry-run", "background", "guide", "drive"],
                                        },
                                        "provider": {"type": "string"},
                                        "decider": {"type": "string"},
                                    },
                                    "required": ["text"],
                                }
                            }
                        },
                    },
                    "responses": {"200": {"description": "Task started"}},
                },
            },
            "/api/v1/tasks/{task_id}": {
                "get": {
                    "operationId": "freefall_task_status",
                    "summary": "Look up one task by numeric id",
                    "parameters": [
                        {
                            "name": "task_id",
                            "in": "path",
                            "required": True,
                            "schema": {"type": "integer"},
                        }
                    ],
                    "responses": {"200": {"description": "Task status"}},
                }
            },
            "/api/v1/act": {
                "post": {
                    "operationId": "freefall_act",
                    "summary": "Run validated command grammar lines through safety",
                    "requestBody": {
                        "required": True,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "lines": {"type": "array", "items": {"type": "string"}},
                                    },
                                    "required": ["lines"],
                                }
                            }
                        },
                    },
                    "responses": {"200": {"description": "Command execution results"}},
                }
            },
            "/api/v1/decide": {
                "post": {
                    "operationId": "freefall_decide",
                    "summary": "Ask structured questions about the screen without acting",
                    "requestBody": {
                        "required": True,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {"questions": {"type": "array", "items": {"type": "object"}}},
                                    "required": ["questions"],
                                }
                            }
                        },
                    },
                    "responses": {"200": {"description": "Structured answers"}},
                }
            },
            "/api/v1/mode": {
                "post": {
                    "operationId": "freefall_set_mode",
                    "summary": "Switch input mode while idle",
                    "requestBody": {
                        "required": True,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "mode": {
                                            "type": "string",
                                            "enum": ["dry-run", "background", "guide", "drive"],
                                        }
                                    },
                                    "required": ["mode"],
                                }
                            }
                        },
                    },
                    "responses": {"200": {"description": "Active mode"}},
                }
            },
            "/api/v1/stop": {
                "post": {
                    "operationId": "freefall_stop",
                    "summary": "Emergency stop running task and pending commands",
                    "responses": {"200": {"description": "Stopped"}},
                }
            },
            "/api/v1/say": {
                "post": {
                    "operationId": "freefall_say",
                    "summary": "Speak a short status/completion report aloud via the desktop app",
                    "requestBody": {
                        "required": True,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {"text": {"type": "string"}},
                                    "required": ["text"],
                                }
                            }
                        },
                    },
                    "responses": {"200": {"description": "Spoken report emitted"}},
                }
            },
            "/api/v1/audit": {
                "get": {
                    "operationId": "freefall_audit",
                    "summary": "List recent callers and actions recorded in the local Freefall audit log",
                    "responses": {"200": {"description": "Recent callers and audit events"}},
                }
            },
            "/api/v1/tools": {
                "get": {
                    "operationId": "freefall_tools_schema",
                    "summary": "Export OpenAI / xAI Grok function-calling tool definitions",
                    "responses": {"200": {"description": "Tool schema list"}},
                }
            },
        },
    }


async def _read_json(request: Request) -> dict:
    try:
        body = await request.json()
    except (json.JSONDecodeError, ValueError) as exc:
        raise ValueError(f"invalid JSON body: {exc}") from exc
    if not isinstance(body, dict):
        raise ValueError("JSON body must be an object")
    return body


def _caller_from_request(request: Request) -> str:
    hdr = request.headers.get("x-freefall-client", "").strip()
    return hdr[:64] if hdr else "HTTP API"


def rest_routes(bridge, *, base_url: str = "http://127.0.0.1:8766") -> list[Route]:
    async def health(_request: Request):
        return JSONResponse(await bridge.health())

    async def observe(request: Request):
        try:
            data = await bridge.call("observe", _client=_caller_from_request(request))
            out = dict(data)
            if "jpeg" in out:
                out["jpeg_base64"] = out.pop("jpeg")
            return JSONResponse(out)
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def list_tasks(_request: Request):
        try:
            return JSONResponse({"tasks": await bridge.call("tasks")})
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def create_task(request: Request):
        try:
            body = await _read_json(request)
            text = body.get("text")
            if not isinstance(text, str) or not text.strip():
                raise ValueError("text is required and must be a non-empty string")
            res = await bridge.call(
                "run_task",
                text=text,
                mode=body.get("mode"),
                provider=body.get("provider"),
                decider=body.get("decider"),
                _client=_caller_from_request(request),
            )
            return JSONResponse(res)
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def task_status(request: Request):
        try:
            raw_id = request.path_params["task_id"]
            task_id = int(raw_id)
            return JSONResponse(await bridge.call("task_status", id=task_id))
        except ValueError as exc:
            return JSONResponse({"error": str(exc)}, status_code=404 if "unknown task" in str(exc) else 400)
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def act(request: Request):
        try:
            body = await _read_json(request)
            lines = body.get("lines")
            if not isinstance(lines, list) or not lines or not all(isinstance(x, str) for x in lines):
                raise ValueError("lines must be a non-empty list of strings")
            return JSONResponse({"results": await bridge.call("act", lines=lines, _client=_caller_from_request(request))})
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def decide(request: Request):
        try:
            body = await _read_json(request)
            questions = body.get("questions")
            if not isinstance(questions, list) or not questions:
                raise ValueError("questions must be a non-empty list")
            return JSONResponse(
                {"answers": await bridge.call("decide", questions=questions, _client=_caller_from_request(request))}
            )
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def set_mode(request: Request):
        try:
            body = await _read_json(request)
            mode = body.get("mode")
            if mode not in ("dry-run", "background", "guide", "drive"):
                raise ValueError("mode must be one of dry-run, background, guide, drive")
            kwargs = {"mode": mode, "_client": _caller_from_request(request)}
            if "target_app" in body and body["target_app"] is not None:
                kwargs["target_app"] = str(body["target_app"])
            return JSONResponse(await bridge.call("set_mode", **kwargs))
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def stop(request: Request):
        try:
            return JSONResponse(await bridge.call("stop", _client=_caller_from_request(request)))
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def say(request: Request):
        try:
            body = await _read_json(request)
            text = body.get("text")
            if not isinstance(text, str) or not text.strip():
                raise ValueError("text is required and must be a non-empty string")
            return JSONResponse(await bridge.call("say", text=text, _client=_caller_from_request(request)))
        except Exception as exc:
            return JSONResponse({"error": str(exc)}, status_code=400)

    async def audit_log(request: Request):
        try:
            limit = int(request.query_params.get("limit", "40"))
        except ValueError:
            limit = 40
        limit = max(1, min(limit, 200))
        return JSONResponse(
            {
                "clients": audit.summarize_clients(limit=200),
                "events": audit.recent_events(limit=limit),
                "path": str(audit.audit_path()),
            }
        )

    async def tools_schema(_request: Request):
        return JSONResponse({"tools": OPENAI_GROK_TOOLS, "base_url": base_url})

    async def openapi(_request: Request):
        return JSONResponse(openapi_spec(base_url))

    return [
        Route("/api/v1/health", health, methods=["GET"]),
        Route("/api/v1/observe", observe, methods=["GET"]),
        Route("/api/v1/tasks", list_tasks, methods=["GET"]),
        Route("/api/v1/tasks", create_task, methods=["POST"]),
        Route("/api/v1/tasks/{task_id}", task_status, methods=["GET"]),
        Route("/api/v1/act", act, methods=["POST"]),
        Route("/api/v1/decide", decide, methods=["POST"]),
        Route("/api/v1/mode", set_mode, methods=["POST"]),
        Route("/api/v1/stop", stop, methods=["POST"]),
        Route("/api/v1/say", say, methods=["POST"]),
        Route("/api/v1/audit", audit_log, methods=["GET"]),
        Route("/api/v1/tools", tools_schema, methods=["GET"]),
        Route("/openapi.json", openapi, methods=["GET"]),
    ]
