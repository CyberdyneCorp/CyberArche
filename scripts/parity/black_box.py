"""Send the same requests to the Python and the Rust backend and compare.

Compared are the status, the body, the headers clients use, and the requests each
backend makes to other services. Ids, times and secrets are replaced by the order
in which they first appear. Fails when an answer differs and `EXPECTED` does not
explain it, and when an operation of `openapi.json` is never requested.

    cargo build --release -p cyberarche-server
    TEST_DATABASE_URL=... TEST_REDIS_URL=... uv run python scripts/parity/black_box.py
"""

from __future__ import annotations

import asyncio
import json
import re
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from typing import Any
from uuid import uuid4

import asyncpg
import httpx
import scenario
import websockets
from backends import ROOT, STUB, Backend, backend, new_store, stub

VOLATILE = re.compile(
    r"(?P<id>[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12})"
    r"|(?P<time>\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|\+00:00)?)"
    r"|(?P<secret>cak_[\w-]+…?|eyJ[\w-]+\.[\w-]+\.[\w-]+|(?<=state=)[^&\"]+)"
    r"|(?P<port>127\.0\.0\.1:181\d\d|(?<=18200/)(?:python|rust))"
)
HEADERS = ("content-type", "content-disposition", "location", "www-authenticate", "set-cookie",
           "x-content-type-options", "x-frame-options", "content-security-policy",
           "referrer-policy", "strict-transport-security", "cache-control", "allow")
# Differences on purpose, by step and by what Rust answers. See design.md.
EXPECTED = [
    (r"nobody GET /workspaces", r"malformed token: "),  # the wording of the JWT library
    (r"alice PUT /workspaces ", r"GET,HEAD,POST"),  # Python names one method only
    (r"CALL rag_query|chat/completions", r"error: workspace_id required"),
    (r'instructions .*"Second save"', r""),  # fails in Python
]


class Names:
    """Replaces every id by `id-1`, `id-2` and so on."""

    def __init__(self) -> None:
        self._known: dict[str, str] = {}

    def __call__(self, value: Any) -> Any:
        text = VOLATILE.sub(self._name, json.dumps(value, sort_keys=True, ensure_ascii=False))
        return json.loads(text)

    def _name(self, found: re.Match) -> str:
        kind = found.lastgroup
        if kind in ("time", "port"):
            return kind
        return self._known.setdefault(found[0], f"{kind}-{len(self._known)}")


class Socket:
    def __init__(self, recorder: Recorder, connection: Any, name: str) -> None:
        self._recorder, self._connection, self._name = recorder, connection, name

    async def __aenter__(self) -> Socket:
        self._socket = await self._connection.__aenter__()
        return self

    async def __aexit__(self, *error: Any) -> None:
        await self._connection.__aexit__(*error)

    async def update(self) -> bytes:
        frame = await asyncio.wait_for(self._socket.recv(), 5)
        self._recorder.note(f"{self._name} frame", frame[0])
        return frame[1:]

    async def blocks(self, known: bytes) -> None:
        """The document after the next update to the known state."""
        state = scenario.ENGINE.merge([known, await self.update()])
        self._recorder.note(f"{self._name} blocks", scenario.ENGINE.read_blocks(state))

    async def send(self, update: bytes) -> None:
        await self._socket.send(b"\x00" + update)

    async def notice(self) -> None:
        notice = json.loads(await asyncio.wait_for(self._socket.recv(), 5))
        self._recorder.note(f"{self._name} notice", notice)

    async def closed(self) -> None:
        try:
            await asyncio.wait_for(self._socket.recv(), 5)
        except websockets.ConnectionClosed as error:
            self._recorder.note(f"{self._name} closed", error.rcvd and error.rcvd.code)


class Recorder:
    """The client the scenario uses. Keeps what a backend answered."""

    def __init__(self, target: Backend, http: httpx.AsyncClient) -> None:
        self._target, self._http = target, http
        self._names = Names()
        self._tokens: dict[str, str] = {}
        self._sessions: dict[str, dict[str, str]] = {}
        self.outside = f"{STUB}/{target.name}"
        self.steps: list[tuple[str, Any]] = []
        self.requested: list[tuple[str, str]] = []

    def note(self, name: str, result: Any) -> None:
        self.steps.append((self._names(name), self._names(parsed(result))))

    async def _authorization(self, user: str) -> dict[str, str]:
        if not user:
            return {}
        if user not in self._tokens:
            self._tokens[user] = (await self._http.get(f"{STUB}/token/{user}")).json()
        return {"authorization": f"Bearer {self._tokens[user]}"}

    async def call(self, user: str, method: str, path: str, body: Any = None, *,
                   headers: dict | None = None, files: dict | None = None,
                   raw: bytes | None = None) -> Any:
        self.requested.append((method, path.split("?")[0]))
        sent = await self._authorization(user) | (headers or {})
        payload = {"json": body} if body is not None else {"content": raw, "files": files}
        url = f"{self._target.api}/api/v1{path}"
        response = await self._http.request(method, url, headers=sent, **payload)
        name = f"{user or 'nobody'} {method} {path} {'' if body is None else json.dumps(body)}"
        answer = decoded(response)
        result = {"status": response.status_code, "body": brief(answer)}
        self.note(name, result | {"headers": headers_of(response)})
        return answer

    async def until(self, path: str, done: Any) -> None:
        """Repeats a request until the worker has done its part."""
        deadline = time.monotonic() + 15
        headers = await self._authorization("alice")
        while time.monotonic() < deadline:
            found = (await self._http.get(f"{self._target.api}/api/v1{path}", headers=headers)).json()
            if done(found):
                break
            await asyncio.sleep(0.1)
        self.note(f"until {path}", found)

    async def _rpc(self, user: str, method: str, params: dict, number: int | None = 1) -> dict:
        """One MCP message, in the session of the user if the server keeps one."""
        headers = await self._authorization(user) | self._sessions.get(user, {})
        headers["accept"] = "application/json, text/event-stream"
        message = {"jsonrpc": "2.0", "method": method, "params": params}
        if number is not None:
            message["id"] = number
        url = f"{self._target.mcp}/mcp"
        response = await self._http.post(url, json=message, headers=headers)
        if session := response.headers.get("mcp-session-id"):
            self._sessions[user] = {"mcp-session-id": session}
        text = response.text
        if response.headers.get("content-type", "").startswith("text/event-stream"):
            text = next(x[6:] for x in text.splitlines() if x.startswith("data: "))
        return json.loads(text)["result"] if text else {}

    async def tool(self, user: str, name: str, arguments: dict) -> Any:
        if user not in self._sessions:
            self._sessions[user] = {}
            client = {"name": "parity", "version": "1"}
            hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client}
            await self._rpc(user, "initialize", hello)
            await self._rpc(user, "notifications/initialized", {}, None)
        result = await self._rpc(user, "tools/call", {"name": name, "arguments": arguments})
        shown = {"error": result.get("isError", False), "data": result.get("structuredContent")}
        if shown["error"]:
            shown["text"] = result["content"][0]["text"]
        self.note(f"{user} tool {name} {json.dumps(arguments)}", shown)
        return shown["data"]

    async def add_connector(self, workspace: str) -> str:
        identifier = uuid4().hex
        connection = await asyncpg.connect(self._target.store.database)
        await connection.execute(
            "INSERT INTO mcp_connectors (id, tenant_id, workspace_id, name, slug, endpoint, enabled,"
            " created_by, created_at, credentials_encrypted)"
            " VALUES ($1, 'acme', $2, 'Tickets', 'tickets', 'https://192.0.2.1/mcp', true,"
            " 'alice', now(), '')",
            identifier,
            workspace,
        )
        await connection.close()
        return identifier

    def socket(self, user: str, document: str) -> Socket:
        url = f"{self._target.api.replace('http', 'ws')}/api/v1/documents/{document}/sync"
        protocols = ["bearer", self._tokens[user]]
        connection = websockets.connect(url, subprotocols=protocols)
        return Socket(self, connection, f"{user} socket")


def decoded(response: httpx.Response) -> Any:
    is_json = response.headers.get("content-type", "").startswith("application/json")
    if is_json and response.content:
        return response.json()
    return response.content.decode("latin-1")


def headers_of(response: httpx.Response) -> dict[str, str]:
    """The headers clients use. Python describes empty bodies as JSON, and leaves
    the security headers out of internal errors."""
    if response.status_code == 500:
        return {}
    shown = {key: response.headers[key] for key in HEADERS if key in response.headers}
    if not response.content:
        shown.pop("content-type", None)
    if "set-cookie" in shown:
        shown["set-cookie"] = re.sub(r" expires=[^;]+;", "", shown["set-cookie"])
    return shown


def brief(answer: Any) -> Any:
    """Of a validation error only the places: wording and number may differ."""
    detail = answer.get("detail") if isinstance(answer, dict) else None
    if isinstance(detail, list):
        return {"invalid": detail[0]["loc"]}
    return answer


def parsed(value: Any) -> Any:
    """Tool arguments and drawings are JSON in a string: spaces do not matter."""
    if isinstance(value, dict):
        embedded = {key for key in ("arguments", "scene") if isinstance(value.get(key), str)}
        return {
            key: json.loads(item) if key in embedded else parsed(item)
            for key, item in value.items()
        }
    return [parsed(item) for item in value] if isinstance(value, list) else value


async def record(target: Backend) -> Recorder:
    async with httpx.AsyncClient(timeout=20) as http:
        recorder = Recorder(target, http)
        await scenario.run(recorder)
        for call in (await http.get(f"{STUB}/calls/{target.name}")).json():
            recorder.note(f"outside {call['method']} {call['path']}", call)
    return recorder


def run(name: str) -> Recorder:
    with new_store(name) as store, backend(name, store) as target:
        try:
            return asyncio.run(record(target))
        except Exception:
            print(f"{name} log:\n{target.log.read_text()[-3000:]}", file=sys.stderr)
            raise


def unrequested(requested: list[tuple[str, str]]) -> list[str]:
    paths = json.loads((ROOT / "crates/http/openapi.json").read_text())["paths"]
    missing = []
    for template, operations in paths.items():
        pattern = re.compile(re.sub(r"\{\w+\}", "[^/]+", template.removeprefix("/api/v1")))
        methods = {method for method, path in requested if pattern.fullmatch(path)}
        missing += [f"{o.upper()} {template}" for o in operations if o.upper() not in methods]
    return missing


def differences(expected: Any, actual: Any, place: str = "") -> list[str]:
    """The smallest parts that differ."""
    if expected == actual:
        return []
    if isinstance(expected, dict) and isinstance(actual, dict):
        keys = sorted(expected.keys() | actual.keys())
        parts = [(key, expected.get(key), actual.get(key)) for key in keys]
    elif isinstance(expected, list) and isinstance(actual, list) and len(expected) == len(actual):
        parts = [(i, *pair) for i, pair in enumerate(zip(expected, actual, strict=True))]
    else:
        shown = (json.dumps(value, ensure_ascii=False)[:600] for value in (expected, actual))
        return [f"  {place}: python {next(shown)}\n  {place}: rust   {next(shown)}"]
    return [line for key, *pair in parts for line in differences(*pair, f"{place}/{key}")]


def is_expected(name: str, difference: str) -> bool:
    return any(re.search(step, name) and re.search(why, difference) for step, why in EXPECTED)


def compare(python: list, rust: list) -> list[str]:
    problems = []
    for (name, expected), (other, actual) in zip(python, rust, strict=False):
        if name != other:
            problems.append(f"the runs diverge:\n  python {name}\n  rust   {other}")
            break
        unexplained = [d for d in differences(expected, actual) if not is_expected(name, d)]
        if unexplained:
            problems.append("\n".join([name[:300], *unexplained]))
    if len(python) != len(rust):
        problems.append(f"python made {len(python)} steps, rust {len(rust)}")
    return problems


def main() -> int:
    with stub(), ThreadPoolExecutor() as pool:
        python, rust = pool.map(run, ("python", "rust"))
    problems = compare(python.steps, rust.steps)
    problems += [f"never requested: {operation}" for operation in unrequested(python.requested)]
    for problem in problems:
        print(problem, end="\n\n")
    print(f"{len(python.steps)} steps compared, {len(problems)} problems")
    return int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
