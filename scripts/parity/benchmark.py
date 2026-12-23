"""Measure memory and latency of both backends under the same load.

One API process each, on the same machine, against the same PostgreSQL and Redis.
The backends take turns, and the best of the rounds counts, because other programs
may disturb a round. CPU time per request depends least on them. Prints a Markdown table for `docs/performance.md`. Needs what `black_box.py`
needs, and the load generator:

    cargo build --release -p cyberarche-server --bin cyberarche --example load
"""

from __future__ import annotations

import json
import os
import subprocess
import time
from pathlib import Path

import httpx
import scenario
from backends import ROOT, STUB, Backend, backend, new_store, stub
from handover import Client

LOAD = ROOT / "target/release/examples/load"
CONNECTIONS, SECONDS, ROUNDS = 16, 2, 3


def megabytes(pid: int) -> float:
    """Memory of a process, with its share of pages that others map too."""
    pids = [pid, *map(int, Path(f"/proc/{pid}/task/{pid}/children").read_text().split())]
    kilobytes = 0
    for process in pids:
        lines = Path(f"/proc/{process}/smaps_rollup").read_text().splitlines()
        kilobytes += next(int(line.split()[1]) for line in lines if line.startswith("Pss:"))
    return round(kilobytes / 1024, 1)


def prepare(client: Client) -> dict[str, tuple[str, ...]]:
    ws = client.send("POST", "/workspaces", {"name": "Load"})["id"]
    document = client.send("POST", "/documents", {"workspace_id": ws, "title": "Long"})["id"]
    blocks = [scenario.paragraph(f"b{n}", f"Paragraph {n} " + "word " * 40) for n in range(300)]
    client.send("POST", f"/documents/{document}/agent/blocks", {"blocks": blocks})
    collection = client.send("POST", f"/workspaces/{ws}/collections", {"name": "Rows"})
    path = f"/collections/{collection['id']}"
    for prop in scenario.PROPERTIES[:8]:
        described = client.send("POST", f"{path}/properties", prop)
    ids = {prop["name"]: prop["id"] for prop in described["properties"]}
    for number in range(200):
        row = client.send("POST", f"{path}/rows", {"title": f"Row {number}"})["id"]
        values = {ids["Points"]: number, ids["Status"]: "Done"}
        client.send("PATCH", f"{path}/rows/{row}", {"values": values})
    view = f"{path}/views/{collection['views'][0]['id']}/rows"
    return {
        "List workspaces": ("/workspaces",),
        "Read 300 blocks": (f"/documents/{document}/blocks",),
        "200 rows with a formula": (view,),
        "Rename a document": (f"/documents/{document}/title", "PATCH", '{"title": "Renamed"}'),
    }


def cpu_seconds(pid: int) -> float:
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


class Contender:
    def __init__(self, target: Backend, token: str) -> None:
        time.sleep(2)
        self._target, self._token = target, token
        self.memory = {f"Idle `{role}`": self._memory(role) for role in target.processes}
        self._requests = prepare(Client(target, token))
        self._results: dict[str, list[dict]] = {name: [] for name in self._requests}

    def _memory(self, role: str) -> str:
        return f"{megabytes(self._target.processes[role].pid)} MB"

    def play(self, name: str) -> None:
        path, *request = self._requests[name]
        url = f"{self._target.api}/api/v1{path}"
        command = [str(LOAD), url, self._token, str(CONNECTIONS), str(SECONDS), *request]
        pid = self._target.processes["api"].pid
        before = cpu_seconds(pid)
        done = subprocess.run(command, check=True, capture_output=True)
        result = json.loads(done.stdout)
        used = (cpu_seconds(pid) - before) * 1000
        result["cpu_ms"] = round(used / (result["per_second"] * SECONDS), 2)
        self._results[name].append(result)

    def results(self) -> dict[str, dict[str, str]]:
        def best(name: str, key: str) -> float:
            values = [result[key] for result in self._results[name]]
            return max(values) if key == "per_second" else min(values)

        memory = self.memory | {"`api` after the load": self._memory("api")}
        speed = {name: f"{best(name, 'per_second')}/s" for name in self._requests}
        latency = {
            name: f"{best(name, 'p50_ms')} / {best(name, 'p95_ms')} ms" for name in self._requests
        }
        cpu = {name: f"{best(name, 'cpu_ms')} ms" for name in self._requests}
        return {
            "Memory": memory,
            "Throughput": speed,
            "Latency, p50 / p95": latency,
            "CPU per request": cpu,
        }

    def names(self) -> list[str]:
        return list(self._requests)


def main() -> None:
    with (
        stub(),
        new_store("benchmark_python") as python_store,
        new_store("benchmark_rust") as rust_store,
        backend("python", python_store) as python,
        backend("rust", rust_store) as rust,
    ):
        token = httpx.get(f"{STUB}/token/alice").json()
        contenders = [Contender(target, token) for target in (python, rust)]
        for _ in range(ROUNDS):
            for name in contenders[0].names():
                for contender in contenders:
                    contender.play(name)
        python_rows, rust_rows = (contender.results() for contender in contenders)
    for title, rows in python_rows.items():
        print(f"\n| {title} | Python | Rust |\n|---|---|---|")
        for row, value in rows.items():
            print(f"| {row} | {value} | {rust_rows[title][row]} |")


if __name__ == "__main__":
    main()
