"""Local stand-ins for the services CyberArche calls, for the parity run.

Every backend gets a base URL of its own (`/python`, `/rust`), so the requests it
makes can be read back from `/calls/<backend>` and compared too. Sign-in works for
any e-mail address with the password `secret`; the tenant is `acme`, except for
`mallory`, who belongs to `globex`.
"""

from __future__ import annotations

import base64
import json
import re
import sys
import time
from collections import defaultdict
from typing import Any

import jwt
import uvicorn
from cryptography.hazmat.primitives.asymmetric import rsa
from fastapi import FastAPI, Request
from fastapi.responses import JSONResponse, Response

ISSUER = "parity-auth"
KEY = rsa.generate_private_key(public_exponent=65537, key_size=2048)
CALLS: dict[str, list[dict[str, Any]]] = defaultdict(list)
RELATIONS = [
    {"target": "Child", "type": "depends_on", "confidence": 90, "evidence": "Needs it"},
    {"target": "Plan 2026", "type": "explains", "confidence": "80", "evidence": "Says so"},
    {"target": "Plan 2026", "type": "invented", "confidence": 99, "evidence": ""},
]
app = FastAPI()


def token(user: str, lifetime: int = 3600) -> str:
    claims = {
        "iss": ISSUER,
        "sub": user,
        "email": f"{user}@example.com",
        "org": {"id": "globex" if user == "mallory" else "acme"},
        "exp": int(time.time()) + lifetime,
    }
    return jwt.encode(claims, KEY, algorithm="RS256", headers={"kid": "parity"})


def tokens(user: str) -> dict[str, Any]:
    return {
        "access_token": token(user),
        "refresh_token": f"refresh-{user}",
        "token_type": "bearer",
        "expires_in": 3600,
    }


@app.get("/calls/{backend}")
def calls(backend: str) -> list[dict[str, Any]]:
    return CALLS[backend]


@app.get("/token/{user}")
def issue(user: str, lifetime: int = 3600) -> str:
    return token(user, lifetime)


@app.get("/{backend}/.well-known/jwks.json")
def jwks(backend: str) -> dict[str, Any]:
    key = json.loads(jwt.algorithms.RSAAlgorithm.to_jwk(KEY.public_key()))
    return {"keys": [key | {"kid": "parity", "alg": "RS256", "use": "sig"}]}


@app.post("/{backend}/api/v1/auth/login")
async def login(backend: str, request: Request) -> Response:
    body = await request.json()
    if body["password"] != "secret":
        return JSONResponse({"detail": "bad credentials"}, 401)
    return JSONResponse(tokens(body["email"].split("@")[0]))


@app.post("/{backend}/api/v1/auth/refresh")
async def refresh(backend: str, request: Request) -> Response:
    given = (await request.json()).get("refresh_token", "")
    if not given.startswith("refresh-"):
        return JSONResponse({"detail": "bad token"}, 401)
    return JSONResponse(tokens(given.removeprefix("refresh-")))


@app.post("/{backend}/api/v1/auth/oauth2/token")
def service_token(backend: str) -> dict[str, Any]:
    return tokens("service")


@app.get("/{backend}/api/v1/orgs/{org}/members")
def members(backend: str, org: str, page: int = 1, page_size: int = 50, search: str = "") -> dict:
    names = ["alice", "bob", "carol", "dave"] if org == "acme" else ["mallory"]
    found = [
        {"id": name, "email": f"{name}@example.com", "avatar_url": None, "is_active": True}
        for name in names
        if search in name
    ]
    start = (page - 1) * page_size
    return {"members": found[start : start + page_size], "total": len(found)}


def completion(message: dict[str, Any]) -> dict[str, Any]:
    return {"model": "stub", "choices": [{"message": message, "finish_reason": "stop"}]}


def chat(body: dict[str, Any]) -> dict[str, Any]:
    """Calls a tool when the user's message asks for it as `CALL name {json}`."""
    last = body["messages"][-1]
    text = last.get("content") or ""
    if "confidence" in json.dumps(body["messages"]):
        return completion({"role": "assistant", "content": json.dumps(RELATIONS)})
    wanted = re.search(r"CALL (\w+) (\{.*\})", text) if last["role"] == "user" else None
    if wanted is None:
        return completion({"role": "assistant", "content": f"# Answer\n\nTo {last['role']}: ok"})
    function = {"name": wanted[1], "arguments": wanted[2]}
    call = {"id": "call-1", "type": "function", "function": function}
    return completion({"role": "assistant", "content": None, "tool_calls": [call]})


def recording(identifier: str) -> dict[str, Any]:
    return {
        "id": identifier,
        "status": "completed",
        "captured_at": "2026-01-02T03:04:05Z",
        "summary": {
            "headline": "Weekly sync",
            "abstract": "We met.",
            "bullets": ["One", "Two"],
            "action_items": [{"text": "Ship it"}],
        },
        "transcription": {"text": "Hello everyone."},
    }


def answer(path: str, body: Any, number: int) -> Response:
    """The answers of the RAG, LLM, web, meetings and interpreter services."""
    png = base64.b64encode(b"\x89PNG\r\n\x1a\nstub").decode()
    answers = [
        (r"chat/completions", lambda _: chat(body)),
        (r"images/generations", lambda _: {"data": [{"b64_json": png}]}),
        (r"api/v1/projects/[^/]+/documents/upload", lambda _: {"task_id": f"task-{number}"}),
        (r"api/v1/projects/[^/]+/tasks/[^/]+", lambda _: {"status": "completed"}),
        (r"api/v1/projects/[^/]+/queries/sync", lambda _: {"result": "From the knowledge base"}),
        (r"api/v1/projects/.*", lambda _: {}),
        (r"api/v1/recordings", lambda _: {"items": [recording("rec-1")]}),
        (r"api/v1/recordings/([^/]+)", lambda found: recording(found[1])),
        (r"api/v1/chat", lambda _: {"reply": "They agreed."}),
        (r"api/v1/search", lambda _: {"results": [{"title": "T", "url": "https://t.test"}]}),
        (r"api/v1/youtube/transcript", lambda _: {"videoId": "v", "text": "Hi", "title": "V"}),
        (r"api/v1/youtube/playlist", lambda _: {"videos": [{"videoId": "v", "title": "V"}]}),
        (r"sessions", lambda _: {"session_id": "s-1"}),
        (r"execute", lambda _: {"success": True, "stdout": "42\n"}),
        (r"webhook|push/.*", lambda _: {}),
    ]
    for pattern, respond in answers:
        if found := re.fullmatch(pattern, path):
            return JSONResponse(respond(found), 201 if path.startswith("push/") else 200)
    return JSONResponse({"detail": f"the stub does not know {path}"}, 404)


@app.api_route("/{backend}/{path:path}", methods=["GET", "POST", "DELETE"])
async def other(backend: str, path: str, request: Request) -> Response:
    raw = await request.body()
    is_json = request.headers.get("content-type", "").startswith("application/json")
    body = json.loads(raw) if is_json and raw else f"{len(raw) > 0} body"
    query = dict(request.query_params)
    CALLS[backend].append({"method": request.method, "path": path, "query": query, "body": body})
    return answer(path, body, len(CALLS[backend]))


if __name__ == "__main__":
    uvicorn.run(app, host="127.0.0.1", port=int(sys.argv[1]), log_level="warning")
