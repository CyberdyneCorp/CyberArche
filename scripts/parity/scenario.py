"""What the parity run asks of each backend: every HTTP operation, the MCP tools
and the realtime relay, with valid and with refused requests."""

from __future__ import annotations

import io
from collections.abc import Awaitable, Callable
from typing import Any, Protocol

from cyberarche.adapters.outbound.crdt.pycrdt_engine import PycrdtEngine
from openpyxl import Workbook

ENGINE = PycrdtEngine()
P256DH = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"


class Api(Protocol):
    outside: str

    async def call(
        self, user: str, method: str, path: str, body: Any = None, **options: Any
    ) -> Any: ...

    async def tool(self, user: str, name: str, arguments: dict) -> Any: ...

    def socket(self, user: str, document: str) -> Any: ...

    async def add_connector(self, workspace: str) -> str: ...

    async def until(self, path: str, done: Callable[[Any], bool]) -> None: ...


def paragraph(block_id: str, text: str) -> dict:
    return {"id": block_id, "type": "paragraph", "data": {"text": text}}


def upload(name: str, content: bytes, content_type: str) -> dict:
    return {"files": {"file": (name, content, content_type)}}


def workbook() -> bytes:
    book = Workbook()
    for row in (["Name", "Count", "Done"], ["A", 1, True], ["B", 2.5, False], ["C", None, None]):
        book.active.append(row)
    output = io.BytesIO()
    book.save(output)
    return output.getvalue()


async def sessions(api: Api) -> None:
    await api.call("", "GET", "/health")
    login = {"email": "alice@example.com", "password": "secret"}
    await api.call("", "POST", "/auth/session", login)
    await api.call("", "POST", "/auth/session/refresh")
    await api.call("", "POST", "/auth/session/logout")
    await api.call("", "POST", "/auth/session/refresh")
    await api.call("", "POST", "/auth/session", login | {"password": "wrong"})
    await api.call("", "GET", "/workspaces")
    await api.call("", "GET", "/workspaces", headers={"authorization": "Bearer a.b.c"})
    await api.call("", "GET", "/workspaces", headers={"authorization": "Basic abc"})
    key = await api.call("alice", "POST", "/api-keys", {"name": "Laptop"})
    await api.call("alice", "POST", "/api-keys", {"name": ""})
    await api.call("alice", "POST", "/api-keys", {"name": "Old", "expires_at": "2020-01-01"})
    await api.call("alice", "GET", "/api-keys")
    bearer = {"headers": {"authorization": f"Bearer {key['secret']}"}}
    await api.call("", "GET", "/workspaces", **bearer)
    await api.call("bob", "DELETE", f"/api-keys/{key['id']}")
    await api.call("alice", "DELETE", f"/api-keys/{key['id']}")
    await api.call("", "GET", "/workspaces", **bearer)
    await api.call("alice", "GET", "/org/users")
    await api.call("alice", "GET", "/org/users?search=o&page=1&page_size=1")
    await api.call("alice", "GET", "/org/users?page=0")


async def workspace(api: Api) -> str:
    await api.call("alice", "POST", "/workspaces", {})
    await api.call("alice", "POST", "/workspaces", {"name": "  "})
    await api.call("alice", "POST", "/workspaces", raw=b"{not json")
    created = await api.call("alice", "POST", "/workspaces", {"name": "Équipe 🚀"})
    base = f"/workspaces/{created['id']}"
    await api.call("alice", "GET", "/workspaces")
    for user in ("alice", "bob", "mallory"):
        await api.call(user, "GET", base)
    await api.call("alice", "GET", "/workspaces/nope")
    for user, role in (("bob", "editor"), ("carol", "viewer"), ("dave", "editor")):
        await api.call("alice", "POST", f"{base}/invites", {"user_id": user, "role": role})
    await api.call("alice", "POST", f"{base}/invites", {"user_id": "bob", "role": "king"})
    await api.call("bob", "POST", f"{base}/invites", {"user_id": "eve", "role": "owner"})
    await api.call("alice", "GET", f"{base}/members")
    await api.call("alice", "PATCH", f"{base}/members/dave", {"role": "viewer"})
    await api.call("bob", "PATCH", f"{base}/members/dave", {"role": "owner"})
    await api.call("alice", "PATCH", f"{base}/members/alice", {"role": "viewer"})
    await api.call("alice", "DELETE", f"{base}/members/dave")
    await api.call("alice", "DELETE", f"{base}/members/alice")
    await api.call("mallory", "GET", f"{base}/members")
    return created["id"]


async def teamspaces(api: Api, ws: str) -> str:
    base = f"/workspaces/{ws}/teamspaces"
    team = await api.call("alice", "POST", base, {"name": "Product", "icon": "🎯"})
    other = await api.call("alice", "POST", base, {"name": "Second"})
    await api.call("alice", "POST", base, {"name": ""})
    await api.call("alice", "GET", base)
    path = f"/teamspaces/{team['id']}"
    for user, role in (("bob", "editor"), ("carol", "viewer")):
        await api.call("alice", "POST", f"{path}/members", {"user_id": user, "role": role})
    await api.call("alice", "GET", f"{path}/members")
    await api.call("carol", "DELETE", f"{path}/members/bob")
    await api.call("alice", "DELETE", f"/teamspaces/{other['id']}/members/alice")
    await api.call("alice", "DELETE", f"/teamspaces/{other['id']}")
    await api.call("bob", "GET", base)
    return team["id"]


async def documents(api: Api, ws: str, team: str) -> str:
    def new(title: str, **more: Any) -> dict:
        return {"workspace_id": ws, "title": title} | more

    document = await api.call("alice", "POST", "/documents", new("Plan", teamspace_id=team))
    path = f"/documents/{document['id']}"
    child = await api.call("bob", "POST", "/documents", new("Loose", parent_id=document["id"]))
    await api.call("alice", "GET", f"/documents/{child['id']}/path")
    child = new("Child", parent_id=document["id"], teamspace_id=team)
    child = await api.call("alice", "POST", "/documents", child)
    private = await api.call("alice", "POST", "/documents", new("Private"))
    await api.call("alice", "POST", "/documents", {"title": "No workspace"})
    await api.call("mallory", "POST", "/documents", new("Foreign"))
    await api.call("alice", "GET", f"/documents?workspace_id={ws}")
    await api.call("alice", "GET", f"/documents?workspace_id={ws}&parent_id={document['id']}")
    await api.call("alice", "GET", "/documents")
    for user in ("alice", "carol", "mallory"):
        await api.call(user, "GET", path)
    await api.call("bob", "GET", f"/documents/{private['id']}")
    await api.call("alice", "GET", f"/documents/{child['id']}/path")
    await api.call("alice", "PATCH", f"{path}/title", {"title": "Plan 2026"})
    await api.call("carol", "PATCH", f"{path}/title", {"title": "No"})
    move = {"parent_id": None, "position": 0}
    await api.call("alice", "POST", f"/documents/{child['id']}/move", move)
    cycle = {"parent_id": document["id"]}
    await api.call("alice", "POST", f"/documents/{document['id']}/move", cycle)
    await api.call("alice", "GET", f"/teamspaces/{team}/documents")

    mention = {"text": "See [[Child]] and _more_"}
    blocks = [
        {"id": "h", "type": "heading", "data": {"text": "Goals", "level": 2}},
        {"id": "p", "type": "paragraph", "data": mention},
        {"id": "t", "type": "table", "data": {"rows": [["a", "b"], ["1", "2"]]}},
        {"id": "c", "type": "code", "data": {"text": "x = 1", "language": "python"}},
    ]
    await api.call("alice", "POST", f"{path}/agent/blocks", {"blocks": blocks})
    await api.call("alice", "POST", f"{path}/agent/blocks", {"blocks": [{"type": "nope"}]})
    await api.call("carol", "POST", f"{path}/agent/blocks", {"blocks": blocks})
    await api.call("alice", "PATCH", f"{path}/agent/blocks/h", {"text": "New **goals**"})
    await api.call("alice", "PATCH", f"{path}/agent/blocks/missing", {"text": "x"})
    await api.call("alice", "PATCH", f"{path}/agent/blocks/p", {"text": "One [[Child]]\n\n- two"})
    await api.call("alice", "DELETE", f"{path}/agent/blocks/t")
    await api.call("carol", "GET", f"{path}/blocks")
    await api.call("alice", "GET", f"/documents/{child['id']}/backlinks")
    await api.call("alice", "GET", f"/teamspaces/{team}/graph")
    await api.call("alice", "GET", f"/teamspaces/{team}/graph/inferred")
    await snapshots(api, path)
    await trash(api, ws, child["id"])
    return document["id"]


async def snapshots(api: Api, path: str) -> None:
    base = f"{path}/snapshots"
    contents = [[paragraph("a", "One")], [paragraph("a", "Two"), paragraph("b", "New")]]
    made = [
        await api.call("alice", "POST", base, {"content": {"blocks": blocks}, "label": label})
        for blocks, label in zip(contents, ("First", None), strict=True)
    ]
    first, second = (snapshot["id"] for snapshot in made)
    await api.call("alice", "GET", base)
    await api.call("alice", "GET", f"{base}/diff?from={first}&to={second}")
    await api.call("alice", "GET", f"{base}/diff?from={first}")
    await api.call("alice", "PATCH", f"{base}/{second}", {"label": "Second"})
    await api.call("alice", "PATCH", f"{base}/nope", {"label": "x"})
    await api.call("carol", "POST", f"{base}/{first}/restore")
    await api.call("alice", "POST", f"{base}/{first}/restore")
    await api.call("alice", "GET", f"{path}/blocks")


async def trash(api: Api, ws: str, document: str) -> None:
    path = f"/documents/{document}"
    await api.call("alice", "DELETE", f"{path}/trash")
    await api.call("alice", "DELETE", path)
    await api.call("alice", "GET", f"/workspaces/{ws}/trash")
    await api.call("alice", "POST", f"{path}/restore")
    await api.call("alice", "DELETE", path)
    await api.call("alice", "DELETE", f"{path}/trash")
    await api.call("alice", "GET", path)


async def folders(api: Api, ws: str, document: str) -> None:
    base = f"/workspaces/{ws}/folders"
    folder = await api.call("alice", "POST", base, {"name": "Ideas"})
    nested = {"name": "Nested", "parent_folder_id": folder["id"]}
    nested = await api.call("alice", "POST", base, nested)
    await api.call("alice", "POST", base, {"name": " "})
    await api.call("alice", "GET", base)
    path = f"/folders/{folder['id']}"
    await api.call("alice", "PATCH", path, {"name": "Better ideas"})
    note = {"workspace_id": ws, "title": "Note"}
    note = await api.call("alice", "POST", "/documents", note)
    location = f"/documents/{note['id']}/location"
    await api.call("alice", "POST", location, {"folder_id": folder["id"]})
    await api.call("alice", "POST", location, {"folder_id": "nope"})
    for view in ("documents", "graph", "graph/inferred"):
        await api.call("alice", "GET", f"{path}/{view}")
    await api.call("alice", "GET", f"/documents/{note['id']}/path")
    await api.call("alice", "GET", f"/workspaces/{ws}/private")
    await api.call("bob", "GET", f"{path}/documents")
    await api.call("alice", "DELETE", path)
    await api.call("alice", "GET", f"/documents/{note['id']}")
    for _ in range(2):
        await api.call("alice", "POST", "/favorites", {"document_id": document})
    await api.call("alice", "GET", "/favorites")
    await api.call("mallory", "POST", "/favorites", {"document_id": document})
    await api.call("alice", "DELETE", f"/favorites/{document}")
    await api.call("alice", "GET", "/favorites")


async def sharing(api: Api, document: str) -> None:
    path = f"/documents/{document}"
    await api.call("alice", "POST", f"{path}/grants", {"user_id": "eve", "role": "viewer"})
    await api.call("eve", "GET", "/shared")
    view = await api.call("alice", "POST", f"{path}/share-links", {"permission": "view"})
    late = {"permission": "edit", "expires_at": "2020-01-01T00:00:00Z"}
    late = await api.call("alice", "POST", f"{path}/share-links", late)
    await api.call("alice", "POST", f"{path}/share-links", {"permission": "own"})
    await api.call("alice", "GET", f"{path}/share-links")
    for link in (view["id"], late["id"], "nope"):
        await api.call("frank", "POST", f"/share-links/{link}/open")
    await api.call("frank", "GET", path)
    await api.call("alice", "DELETE", f"{path}/share-links/{view['id']}")
    await api.call("grace", "POST", f"/share-links/{view['id']}/open")
    comment = {"block_id": "a", "body": "Hi @bob, please look"}
    comment = await api.call("alice", "POST", f"{path}/comments", comment)
    await api.call("alice", "POST", f"{path}/comments", {"block_id": "a", "body": ""})
    await api.call("frank", "POST", f"{path}/comments", {"block_id": "a", "body": "x"})
    await api.call("bob", "GET", f"{path}/comments")
    await api.call("bob", "POST", f"{path}/comments/{comment['id']}/resolve")
    await api.call("bob", "POST", f"{path}/comments/nope/resolve")


async def notifications(api: Api) -> None:
    listed = await api.call("bob", "GET", "/notifications")
    await api.call("bob", "GET", "/notifications/unread-count")
    for notification in listed[:1]:
        await api.call("bob", "POST", f"/notifications/{notification['id']}/read")
    await api.call("bob", "POST", "/notifications/nope/read")
    await api.call("bob", "POST", "/notifications/read-all")
    await api.call("bob", "GET", "/notifications/unread-count")
    await api.call("bob", "GET", "/notification-preferences")
    wanted = dict.fromkeys(("email", "push", "mentions", "agent_results"), True)
    wanted = {f"{name}_enabled": value for name, value in wanted.items()}
    await api.call("bob", "PUT", "/notification-preferences", wanted)
    await api.call("bob", "PUT", "/notification-preferences", {"push_enabled": True})
    await api.call("bob", "GET", "/push/vapid-public-key")
    endpoint = f"{api.outside}/push/bob"
    keys = {"p256dh": P256DH, "auth": "BTBZMqHH6r4Tts7J_aSIgg"}
    await api.call("bob", "POST", "/push/subscriptions", {"endpoint": endpoint, "keys": keys})
    await api.call("bob", "POST", "/push/subscriptions", {"endpoint": endpoint})
    await api.call("bob", "DELETE", "/push/subscriptions", {"endpoint": endpoint})


PROPERTIES = [
    {"name": "Status", "type": "select", "options": ["Todo", "Done"]},
    {"name": "Points", "type": "number"},
    {"name": "Tags", "type": "multi_select", "options": ["x", "y"]},
    {"name": "Due", "type": "date", "reminder_minutes": 30},
    {"name": "Ready", "type": "checkbox"},
    {"name": "Site", "type": "url"},
    {"name": "Text", "type": "text"},
    {"name": "Double", "type": "formula", "formula": "prop('Points') * 2"},
    {"name": "Broken", "type": "formula", "formula": "1 +"},
    {"name": "Odd", "type": "sparkle"},
]


async def collections(api: Api, ws: str) -> None:
    base = f"/workspaces/{ws}/collections"
    tasks = await api.call("alice", "POST", base, {"name": "Tasks"})
    await api.call("alice", "POST", base, {"name": ""})
    path = f"/collections/{tasks['id']}"
    for prop in PROPERTIES:
        await api.call("alice", "POST", f"{path}/properties", prop)
    link = {"name": "Parts", "type": "relation", "relation_collection_id": tasks["id"]}
    described = await api.call("alice", "POST", f"{path}/properties", link)
    ids = {prop["name"]: prop["id"] for prop in described["properties"]}
    rollup = {
        "name": "Sum",
        "type": "rollup",
        "rollup_relation_property_id": ids["Parts"],
        "rollup_target_property_id": ids["Points"],
        "rollup_function": "sum",
    }
    await api.call("alice", "POST", f"{path}/properties", rollup)
    rows = [
        (await api.call("alice", "POST", f"{path}/rows", {"title": title}))["id"]
        for title in ("Alpha", "beta", "Gamma", "")
    ]
    values = {
        "Status": "Done",
        "Points": 3,
        "Tags": ["x"],
        "Due": "2030-01-02",
        "Ready": True,
        "Site": "https://a.test",
        "Text": "Ünï",
        "Parts": rows[1:3],
    }
    for name, value in values.items():
        change = {"property_id": ids[name], "value": value}
        await api.call("alice", "PATCH", f"{path}/rows/{rows[0]}", change)
    for name, value in {"Status": "Nope", "Points": "abc", "Due": "soon", "Double": 1}.items():
        change = {"property_id": ids[name], "value": value}
        await api.call("alice", "PATCH", f"{path}/rows/{rows[1]}", change)
    many = {"values": {ids["Points"]: 1.5, ids["Text"]: "b"}}
    await api.call("alice", "PATCH", f"{path}/rows/{rows[1]}", many)
    bulk = {"ids": rows[2:], "property_id": ids["Points"], "value": 10}
    await api.call("alice", "POST", f"{path}/rows/bulk-set", bulk)
    await api.call("alice", "GET", f"{path}/rows")
    await views(api, path, ids)
    await api.call("alice", "DELETE", f"{path}/rows/{rows[3]}")
    await api.call("alice", "POST", f"{path}/rows/bulk-delete", {"ids": rows[2:3]})
    rename = {"name": "State", "options": ["Todo", "Doing", "Done"]}
    await api.call("alice", "PATCH", f"{path}/properties/{ids['Status']}", rename)
    await api.call("alice", "PATCH", f"{path}/properties/nope", {"name": "x"})
    await api.call("alice", "DELETE", f"{path}/properties/{ids['Tags']}")
    await api.call("alice", "PATCH", path, {"name": "Work"})
    await api.call("mallory", "GET", path)
    await api.call("alice", "GET", path)
    await api.call("alice", "GET", f"{path}/rows")
    await api.call("alice", "GET", base)
    second = await api.call("alice", "POST", base, {"name": "Short-lived"})
    await api.call("alice", "DELETE", f"/collections/{second['id']}")


async def views(api: Api, path: str, ids: dict[str, str]) -> None:
    created = await api.call("alice", "POST", f"{path}/views", {"name": "Board", "kind": "board"})
    view = f"{path}/views/{created['id']}"
    changes = [
        {"filters": [{"property_id": ids["Points"], "op": "gt", "value": 2}]},
        {"filters": [{"property_id": ids["Status"], "op": "is_empty"}]},
        {"filters": [{"property_id": ids["Tags"], "op": "contains", "value": "x"}]},
        {"filters": [{"property_id": ids["Due"], "op": "before", "value": "2031-01-01"}]},
        {"filters": [{"property_id": ids["Points"], "op": "strange", "value": 1}]},
        {"filters": [], "sorts": [{"property_id": ids["Points"], "direction": "desc"}]},
        {"sorts": [{"property_id": "title"}], "group_by": ids["Status"], "date_by": ids["Due"]},
        {"name": "Renamed"},
    ]
    for change in changes:
        await api.call("alice", "PATCH", view, change)
        await api.call("alice", "GET", f"{view}/rows")
    await api.call("alice", "DELETE", view)
    await api.call("alice", "GET", f"{view}/rows")


async def files(api: Api, ws: str) -> None:
    base = f"/workspaces/{ws}"
    png = b"\x89PNG\r\n\x1a\nimage"
    image = await api.call("alice", "POST", f"{base}/files", **upload("a.png", png, "image/png"))
    await api.call("carol", "GET", f"{base}/files/{image['id']}")
    await api.call("mallory", "GET", f"{base}/files/{image['id']}")
    await api.call("alice", "GET", f"{base}/files/nope")
    html = upload("a.html", b"<script>1</script>", "text/html")
    await api.call("alice", "POST", f"{base}/files", **html)
    await api.call("alice", "POST", f"{base}/files", {})
    markdown = "# Título\n\nText **bold**\n\n- a\n- b\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\n```py\n1\n```\n"
    imports = {
        "notes.md": (markdown.encode(), "text/markdown"),
        "plain.txt": (b"One\n\nTwo\n", "text/plain"),
        "table.csv": (b"Name,Count\nA,1\nB,2\n", "text/csv"),
        "book.xlsx": (workbook(), "application/octet-stream"),
        "broken.docx": (b"not a zip", "application/octet-stream"),
        "tool.exe": (b"MZ", "application/octet-stream"),
    }
    for name, (content, content_type) in imports.items():
        done = await api.call(
            "alice", "POST", f"{base}/import", **upload(name, content, content_type)
        )
        for document in done if isinstance(done, list) else []:
            await api.call("alice", "GET", f"/documents/{document['id']}/blocks")
    await api.call("alice", "GET", f"{base}/collections")


async def knowledge(api: Api, ws: str) -> None:
    base = f"/workspaces/{ws}/knowledge"
    facts = upload("facts.txt", b"CyberArche facts", "text/plain")
    source = await api.call("alice", "POST", f"{base}/files", **facts)
    await api.call("alice", "POST", f"{base}/files", **facts)
    await api.call("carol", "POST", f"{base}/files", **facts)
    await api.call("alice", "GET", f"{base}/files")
    await api.call("alice", "GET", f"{base}/tasks/{source['task_id']}")
    await api.call("alice", "GET", f"{base}/tasks/nope")
    webhook = f"/webhooks/rag/{source['task_id']}"
    done = {"status": "failed", "error_message": "broken"}
    await api.call("", "POST", webhook, done)
    await api.call("", "POST", webhook, done, headers={"x-webhook-secret": "rag-secret"})
    await api.call("alice", "GET", f"{base}/files")
    await api.call("alice", "POST", f"{base}/query", {"query": "What?"})
    await api.call("alice", "POST", f"{base}/query", {"query": "What?", "mode": "psychic"})
    await api.call("alice", "DELETE", f"{base}/files/facts.txt")
    await api.call("alice", "DELETE", f"{base}/files/facts.txt")
    later = upload("later.txt", b"Queued", "text/plain")
    await api.call("alice", "POST", f"{base}/files/async", **later)
    await api.until(f"{base}/files", lambda found: len(found) == 1)


TOOL_CALLS = [
    'read_document {"document_id": "DOCUMENT"}',
    'insert_blocks {"blocks": [{"type": "heading", "data": {"text": "By agent", "level": 1}}]}',
    'update_block {"block_id": "a", "text": "Changed"}',
    'delete_block {"block_id": "missing"}',
    'rag_query {"query": "facts"}',
    'web_search {"query": "news"}',
    'youtube_transcript {"video": "abc"}',
    'youtube_playlist {"playlist": "abc"}',
    'list_meetings {}',
    'get_meeting_transcript {"recording_id": "rec-1"}',
    'ask_meetings {"question": "What was agreed?"}',
    'run_python {"code": "print(42)"}',
    'create_mindmap {"central": "Map", "branches": [{"label": "A", "children": ["B"]}]}',
    'generate_image {"prompt": "A fox"}',
    'remember {"text": "Likes tea"}',
    'list_memories {}',
    'forget {"memory_id": "nope"}',
    'unknown_tool {}',
]


async def agent(api: Api, ws: str, document: str) -> None:
    path = f"/documents/{document}/agent"
    await api.call("alice", "POST", f"{path}/ask", {"instruction": "Hello"})
    history = [{"role": "user", "content": "Earlier"}, {"role": "assistant", "content": "Yes"}]
    ask = {"instruction": "And now?", "history": history, "reasoning": True}
    await api.call("alice", "POST", f"{path}/ask", ask)
    for call in TOOL_CALLS:
        instruction = f"CALL {call.replace('DOCUMENT', document)}"
        await api.call("alice", "POST", f"{path}/ask", {"instruction": instruction})
    await api.call("carol", "POST", f"{path}/ask", {"instruction": f"CALL {TOOL_CALLS[1]}"})
    await api.call("mallory", "POST", f"{path}/ask", {"instruction": "Hi"})
    await api.call("alice", "POST", f"{path}/ask", {})
    await api.call("alice", "POST", f"{path}/summarize", {})
    await api.call("alice", "POST", f"{path}/draft", {"instruction": "A page"})
    for action in ("rewrite", "shorten", "translate", "explode"):
        transform = {"text": "hello", "action": action, "target": "French"}
        await api.call("alice", "POST", f"{path}/transform", transform)
    await api.call("alice", "POST", f"{path}/continue", {"preceding_text": "Once"})
    table = upload("table.csv", b"a,b\n1,2\n", "text/csv")
    await api.call("alice", "POST", f"{path}/ingest", **table)
    await api.call("alice", "GET", f"{path}/runs")
    await api.call("alice", "GET", f"/documents/{document}/blocks")
    await api.call("alice", "POST", f"/workspaces/{ws}/chat", {"instruction": "What is planned?"})


async def persona(api: Api, ws: str, document: str) -> None:
    base = f"/workspaces/{ws}/agent"
    await api.call("alice", "GET", f"{base}/instructions")
    for user, scope in (("alice", "workspace"), ("carol", "workspace"), ("bob", "personal")):
        await api.call(user, "PUT", f"{base}/instructions", {"scope": scope, "text": "Be brief"})
    await api.call("bob", "GET", f"{base}/instructions")
    ask = {"instruction": "With persona"}
    await api.call("bob", "POST", f"/documents/{document}/agent/ask", ask)
    await api.call("bob", "DELETE", f"{base}/instructions?scope=personal")
    again = {"scope": "workspace", "text": "Second save"}
    await api.call("alice", "PUT", f"{base}/instructions", again)
    await api.call("alice", "DELETE", f"{base}/instructions")
    memory = await api.call("bob", "POST", f"{base}/memories", {"text": "Ships on Friday"})
    await api.call("bob", "POST", f"{base}/memories", {"text": "password: hunter2secret"})
    await api.call("bob", "GET", f"{base}/memories")
    await api.call("bob", "PATCH", f"{base}/memories/{memory['id']}", {"text": "On Monday"})
    await api.call("bob", "DELETE", f"{base}/memories/{memory['id']}")

    skill = {"name": "Brief", "instruction": "Write on {{topic}} for {{who}}", "description": "d"}
    made = await api.call("bob", "POST", f"{base}/skills", skill)
    await api.call("bob", "POST", f"{base}/skills", skill | {"name": ""})
    await api.call("bob", "GET", f"{base}/skills")
    path = f"{base}/skills/{made['id']}"
    values = {"values": {"topic": "tea", "who": "all"}}
    await api.call("bob", "POST", f"{path}/instantiate", values)
    await api.call("bob", "POST", f"{path}/instantiate", {"values": {}})
    await api.call("bob", "PUT", path, skill | {"instruction": "Fixed"})
    await api.call("bob", "DELETE", path)

    task = {"name": "Digest", "instruction": "Sum up", "schedule_cron": "0 9 * * 1"}
    made = await api.call("bob", "POST", f"{base}/tasks", task | {"document_id": document})
    await api.call("bob", "POST", f"{base}/tasks", task | {"schedule_cron": "whenever"})
    path = f"{base}/tasks/{made['id']}"
    await api.call("bob", "PATCH", path, {"enabled": False})
    await api.call("bob", "GET", f"{base}/tasks")
    await api.call("bob", "GET", f"{path}/runs")
    await api.call("bob", "DELETE", path)


async def integrations(api: Api, ws: str, team: str, document: str) -> None:
    base = f"/workspaces/{ws}"
    await api.call("alice", "GET", "/meetings")
    notes = {"recording_id": "rec-1", "teamspace_id": team}
    notes = await api.call("alice", "POST", f"{base}/meeting-notes", notes)
    await api.call("alice", "GET", f"/documents/{notes['id']}/blocks")
    await api.call("alice", "GET", f"{base}/google/status")
    await api.call("alice", "GET", f"{base}/google/connect?groups=drive")
    await api.call("", "GET", "/google/callback?code=x&state=forged")
    event = {"summary": "S", "start": "2030-01-01T10:00:00Z", "end": "2030-01-01T11:00:00Z"}
    await api.call("alice", "POST", f"{base}/google/calendar/events", event)
    await api.call("alice", "DELETE", f"{base}/google")
    connector = {"name": "Tickets", "endpoint": "https://192.0.2.1/mcp", "credentials": "k"}
    await api.call("alice", "POST", f"{base}/connectors", connector)
    inside = connector | {"name": "In", "endpoint": "http://127.0.0.1/mcp"}
    await api.call("alice", "POST", f"{base}/connectors", inside)
    await api.call("carol", "POST", f"{base}/connectors", connector)
    # Only a public MCP server can be registered, so this one is put in the table.
    made = await api.add_connector(ws)
    await api.call("alice", "POST", f"{base}/connectors", connector)
    await api.call("alice", "PATCH", f"{base}/connectors/{made}", {"enabled": False})
    await api.call("alice", "GET", f"{base}/connectors")
    await api.call("alice", "GET", f"{base}/connectors/tools")
    await api.call("alice", "DELETE", f"{base}/connectors/{made}")
    template = {"name": "Plan", "document_id": document}
    template = await api.call("alice", "POST", f"{base}/templates", template)
    await api.call("alice", "GET", f"{base}/templates")
    use = f"{base}/templates/{template['id']}/instantiate"
    copy = await api.call("alice", "POST", use, {"title": "Copy", "teamspace_id": team})
    await api.call("alice", "GET", f"/documents/{copy['id']}/blocks")
    await api.call("alice", "DELETE", f"/templates/{template['id']}")
    for query in ("q=plan", "q=agent&limit=1", "q=", "q=plan&limit=x", ""):
        await api.call("alice", "GET", f"{base}/search?{query}")
        await api.call("alice", "GET", f"{base}/search/content?{query}")
    await api.call("alice", "GET", "/nowhere")
    await api.call("alice", "PUT", "/workspaces", {})


async def mcp(api: Api, ws: str, document: str) -> None:
    await api.tool("alice", "list_workspaces", {})
    await api.tool("alice", "list_teamspaces", {"workspace_id": ws})
    await api.tool("alice", "search_documents", {"query": "plan"})
    made = await api.tool("alice", "create_document", {"workspace_id": ws, "title": "By MCP"})
    mine = {"document_id": made["id"]}
    await api.tool("alice", "insert_blocks", mine | {"blocks": [paragraph("m", "# Hi\n\nyou")]})
    await api.tool("alice", "read_document", mine)
    await api.tool("mallory", "read_document", {"document_id": document})
    await api.tool("alice", "rag_query", {"workspace_id": ws, "query": "facts"})
    content = {"filename": "m.txt", "content_base64": "aGVsbG8="}
    await api.tool("alice", "ingest_file", {"workspace_id": ws} | content)
    await api.tool("alice", "web_search", {"query": "news"})
    await api.tool("alice", "youtube_transcript", {"video": "abc"})
    new = {"type": "heading", "data": {"text": "Head", "level": 2}}
    await api.tool("alice", "insert_blocks", mine | {"blocks": [paragraph("z", "last")]})
    await api.tool("alice", "replace_block", mine | {"block_id": "z", "block": new})
    await api.tool("alice", "read_document", mine)


async def realtime(api: Api, document: str) -> None:
    async with api.socket("alice", document) as first, api.socket("bob", document) as second:
        state = await first.update()
        known = await second.update()
        edited = ENGINE.append_blocks(state, [paragraph("live", "Typed live")])
        await first.send(edited)
        await second.blocks(known)
    async with api.socket("carol", document) as reader:
        state = await reader.update()
        await reader.send(ENGINE.append_blocks(state, [paragraph("no", "Not allowed")]))
        await reader.notice()
    async with api.socket("mallory", document) as stranger:
        await stranger.closed()
    await api.call("alice", "GET", f"/documents/{document}/blocks")


async def run(api: Api) -> None:
    await sessions(api)
    ws = await workspace(api)
    team = await teamspaces(api, ws)
    document = await documents(api, ws, team)
    steps: list[Callable[[], Awaitable[None]]] = [
        lambda: folders(api, ws, document),
        lambda: sharing(api, document),
        lambda: notifications(api),
        lambda: collections(api, ws),
        lambda: files(api, ws),
        lambda: knowledge(api, ws),
        lambda: agent(api, ws, document),
        lambda: persona(api, ws, document),
        lambda: integrations(api, ws, team, document),
        lambda: mcp(api, ws, document),
        lambda: realtime(api, document),
    ]
    for step in steps:
        await step()
