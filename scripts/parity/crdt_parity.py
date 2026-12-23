"""Run the same random block edits through the Python and Rust CRDT engines.

Each engine starts from a state the other could have written. The resulting
blocks must agree, and Python must read the state that Rust produced: a rollback
depends on that.
"""

from __future__ import annotations

import json
import random
import subprocess
import sys

from cyberarche.adapters.outbound.crdt.pycrdt_engine import PycrdtEngine

CASES = 1500
ENGINE = PycrdtEngine()
VALUES = [
    None, True, False, 0, 1, -7, 2.5, -0.1, 1e300, 2**31, -(2**31), 2**40, 2**53, 2**60,
    "", "text", "é 日本 🎉", [], {}, [1, "a", None, [2.0]], {"x": 1, "y": {"z": [True]}},
]


def block(rng: random.Random) -> dict:
    keys = rng.sample(["text", "level", "rows", "scene", "checked"], rng.randint(0, 4))
    return {
        "id": f"b{rng.randint(1, 8)}",
        "type": rng.choice(["paragraph", "heading", "table"]),
        "data": {key: rng.choice(VALUES) for key in keys},
    }


def unique(blocks: list[dict]) -> list[dict]:
    return list({b["id"]: b for b in blocks}.values())


def case(rng: random.Random, state: bytes) -> dict:
    ids = [b["id"] for b in ENGINE.read_blocks(state)]
    fresh = [b for b in unique([block(rng) for _ in range(3)]) if b["id"] not in ids]
    op = rng.choice(["append", "restore", "insert", "update", "replace", "delete"])
    if not ids and op not in ("append", "restore"):
        op = "append"
    result = {"op": op, "state": state.hex(), "id": rng.choice(ids) if ids else None}
    match op:
        case "append" | "insert":
            result["arg"] = fresh
        case "restore":
            kept = [b for b in ENGINE.read_blocks(state) if rng.random() < 0.6]
            wanted = unique(kept + [block(rng) for _ in range(rng.randint(0, 3))])
            rng.shuffle(wanted)
            result["arg"] = wanted
        case "update":
            result["arg"] = block(rng)["data"]
        case "replace":
            result["arg"] = block(rng)
    return result


def python_result(item: dict) -> bytes:
    state = bytes.fromhex(item["state"])
    match item["op"]:
        case "append":
            update = ENGINE.append_blocks(state, item["arg"])
        case "insert":
            update = ENGINE.insert_blocks_after(state, item["id"], item["arg"])
        case "update":
            update = ENGINE.update_block(state, item["id"], item["arg"])
        case "replace":
            update = ENGINE.replace_block(state, item["id"], item["arg"])
        case "delete":
            update = ENGINE.delete_block(state, item["id"])
        case _:
            update = ENGINE.replace_blocks(state, item["arg"])
    return ENGINE.merge([state, update])


def rust_results(items: list[dict]) -> list[dict]:
    command = ["cargo", "run", "-q", "--locked", "-p", "cyberarche-crdt"]
    lines = "\n".join(json.dumps(item) for item in items)
    done = subprocess.run(
        [*command, "--example", "apply_ops"],
        input=lines, capture_output=True, text=True, check=False,
    )
    if done.returncode:
        sys.exit(done.stderr)
    return [json.loads(line) for line in done.stdout.splitlines()]


def main() -> int:
    rng = random.Random(20260101)
    items, expected, state = [], [], b""
    for index in range(CASES):
        item = case(rng, state)
        after = python_result(item)
        items.append(item)
        expected.append(ENGINE.read_blocks(after))
        state = after if index % 40 else b""
    rust = rust_results(items)
    # Continue from the states Rust wrote, so both directions are covered.
    second = [case(rng, bytes.fromhex(result["state"])) for result in rust]
    for item, blocks, result in zip(items, expected, rust, strict=True):
        reread = ENGINE.read_blocks(bytes.fromhex(result["state"]))
        if not blocks == result["blocks"] == reread:
            print(json.dumps(item)[:600], blocks, result["blocks"], reread, sep="\n")
            return 1
    for item, result in zip(second, rust_results(second), strict=True):
        blocks = ENGINE.read_blocks(python_result(item))
        if blocks != result["blocks"]:
            print(json.dumps(item)[:600], blocks, result["blocks"], sep="\n")
            return 1
    print(f"{len(items) + len(second)} edits agree")
    return 0


if __name__ == "__main__":
    sys.exit(main())
