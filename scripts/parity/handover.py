"""Let one backend continue on the database and files of the other.

Python hands over to Rust, as in the cut-over, and Rust to Python, as in a
rollback. The second backend must answer every question like the first one did,
accept its API keys and edit its documents. `crypto_vectors.py` covers encrypted
credentials.
Needs what `black_box.py` needs.
"""

from __future__ import annotations

import sys
from typing import Any

import httpx
import scenario
from backends import STUB, Backend, backend, new_store, stub

PNG = b"\x89PNG\r\n\x1a\nimage"


class Client:
    def __init__(self, target: Backend, token: str) -> None:
        self.target = target
        self._http = httpx.Client(
            base_url=f"{target.api}/api/v1", headers={"authorization": f"Bearer {token}"}
        )

    def send(self, method: str, path: str, body: Any = None, **options: Any) -> Any:
        response = self._http.request(method, path, json=body, **options)
        response.raise_for_status()
        is_json = response.headers.get("content-type") == "application/json"
        return response.json() if is_json and response.content else response.content


def create(client: Client) -> tuple[str, list[str], str]:
    """Leaves one of everything behind. Returns an API key and what to read back."""
    ws = client.send("POST", "/workspaces", {"name": "Équipe"})["id"]
    team = client.send("POST", f"/workspaces/{ws}/teamspaces", {"name": "Team"})["id"]
    new = {"workspace_id": ws, "teamspace_id": team, "title": "Plan"}
    document = f"/documents/{client.send('POST', '/documents', new)['id']}"
    blocks = [scenario.paragraph(f"b{number}", f"Text {number} 🎉") for number in range(5)]
    client.send("POST", f"{document}/agent/blocks", {"blocks": blocks})
    client.send("DELETE", f"{document}/agent/blocks/b3")
    client.send("POST", f"{document}/snapshots", {"content": {"blocks": blocks}, "label": "One"})
    client.send("POST", f"{document}/comments", {"block_id": "b1", "body": "Hi @bob"})
    client.send("POST", f"{document}/share-links", {"permission": "view"})
    client.send("PUT", f"/workspaces/{ws}/agent/instructions", {"scope": "personal", "text": "Hi"})
    task = {"name": "T", "instruction": "I", "schedule_cron": "0 9 * * 1"}
    client.send("POST", f"/workspaces/{ws}/agent/tasks", task)
    collection = client.send("POST", f"/workspaces/{ws}/collections", {"name": "Tasks"})["id"]
    collection = f"/collections/{collection}"
    for prop in scenario.PROPERTIES[:8]:
        described = client.send("POST", f"{collection}/properties", prop)
    row = client.send("POST", f"{collection}/rows", {"title": "Row"})["id"]
    points = next(p["id"] for p in described["properties"] if p["name"] == "Points")
    change = {"property_id": points, "value": 2.5}
    client.send("PATCH", f"{collection}/rows/{row}", change)
    image = {"file": ("a.png", PNG, "image/png")}
    image = client.send("POST", f"/workspaces/{ws}/files", files=image)["id"]
    text = {"file": ("facts.txt", b"Facts", "text/plain")}
    client.send("POST", f"/workspaces/{ws}/knowledge/files", files=text)
    key = client.send("POST", "/api-keys", {"name": "Laptop"})["secret"]
    lists = ("members", "teamspaces", "collections", "knowledge/files", "agent/tasks")
    lists += ("agent/instructions", "connectors", "trash")
    paths = ["/workspaces", document, collection, f"{collection}/rows"]
    paths += [f"{document}/{part}" for part in ("blocks", "snapshots", "comments", "share-links")]
    paths += [f"/workspaces/{ws}/{part}" for part in (*lists, f"files/{image}")]
    return key, paths, document


def handover(first: str, second: str, token: str) -> list[str]:
    with new_store("handover") as store:
        with backend(first, store, ("api",)) as target:
            client = Client(target, token)
            key, paths, document = create(client)
            expected = {path: client.send("GET", path) for path in paths}
        with backend(second, store, ("api",)) as target:
            client = Client(target, key)
            problems = [
                f"{first} to {second}: {path}\n  {expected[path]}\n  {actual}"
                for path in paths
                if (actual := client.send("GET", path)) != expected[path]
            ]
            client.send("POST", f"{document}/agent/blocks", {"blocks": [scenario.paragraph("n", "x")]})
            changed = client.send("GET", f"{document}/blocks")
        with backend(first, store, ("api",)) as target:
            if Client(target, key).send("GET", f"{document}/blocks") != changed:
                problems.append(f"{first} does not read the edit of {second}")
    print(f"{first} to {second}: {len(paths)} answers compared")
    return problems


def main() -> int:
    with stub():
        token = httpx.get(f"{STUB}/token/alice").json()
        problems = handover("python", "rust", token) + handover("rust", "python", token)
    for problem in problems:
        print(problem)
    return int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
