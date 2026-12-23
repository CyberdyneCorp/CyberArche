"""Generate reference vectors for the Rust agent helpers from the Python agent.

Usage: uv run python scripts/parity/agent_vectors.py
Output is deterministic. Remove together with the Python backend.
"""

from __future__ import annotations

import json
import random
from pathlib import Path

from cyberarche.application.use_cases import agent
from cyberarche.application.use_cases.excalidraw_scene import build_mindmap, describe_scene

OUT = Path(__file__).resolve().parents[2] / "crates/application/tests/vectors/agent.jsonl"

FRAGMENTS = [
    "# Title", "## Two  ", "##### five", "#nospace", "plain prose", "  indented prose", "", "   ",
    "- item", "* star", "+ plus", "-nospace", "1. one", "12) twelve", "1.x", "> quote", ">none",
    "- [ ] open", "[x] done", "[X] upper", "- [y] no", "---", "***", "___", "--- ", "----",
    "$$a + b$$", "$$", "\\[ x^2 \\]", "\\[", "\\(y\\) inline", "\\( z \\) and \\(w\\)", "$inline$",
    "```", "```python", "```Mermaid", "```c++", "print('hi')", "```js extra", "graph TD; A-->B",
    "Ünï ß → end", "a $$x$$ b $$y$$ c", "text ```inline``` text", "\ttabbed", "- \\(m\\)",
]

BLOCKS = [
    {}, {"type": "paragraph"}, {"id": "p", "type": "paragraph", "data": {"text": "hi"}},
    {"id": "p", "type": "paragraph", "data": {"text": 5}}, {"id": "p", "type": "x", "data": None},
    {"id": "c", "type": "code", "data": {"source": " x = 1 \n"}}, {"type": "code", "data": {}},
    {"type": "code", "data": {"code": "y", "lang": "py"}}, {"type": "code", "data": {"source": "  ", "text": "t"}},
    {"type": "latex", "data": {"content": "E"}}, {"type": "mermaid", "data": {"text": "graph"}},
    {"type": "image", "data": {"src": "s"}}, {"type": "embed", "data": {"href": "h"}},
    {"type": "image", "data": {"url": " "}}, {"type": "image", "data": {"url": "u", "src": "s"}},
    {"id": "t", "type": "table", "data": {}}, {"id": "t", "type": "table", "data": {"header": ["A", "B"]}},
    {"id": "t", "type": "table", "data": {"header": ["A"], "rows": [["a\nb"], [1], [True], [None], []]}},
    {"id": "e", "type": "excalidraw", "data": {}}, {"id": "e", "type": "excalidraw", "data": {"scene": "{"}},
]

MAPS = [
    ("AI", [{"label": "ML", "children": ["DL", "RL"]}, "NLP", "Vision"]),
    ("  spaced  ", ["", "  x ", {"label": " ", "children": ["", "ok"]}]),
    ("One", ["only"]), ("Long", ["a rather long label that is wider than its box", "Ünï"]),
    ("Many", [f"b{i}" for i in range(9)]), ("Nums", [1, 2.5, True]),
]

SCENES = [
    "", "  ", "{bad", "[]", "3", {}, {"elements": []}, {"elements": [1, {"isDeleted": True, "id": "a"}]},
    {"elements": [{"id": "r", "type": "rectangle"}]},
    {"elements": [{"id": "l", "type": "line"}]},
    {"elements": [{"id": "t", "type": "text", "text": " free "}, {"id": "u", "type": "text", "text": " "}]},
    {"elements": [
        {"id": "a", "type": "ellipse"}, {"id": "b", "type": "diamond"},
        {"id": "t", "type": "text", "text": "A", "containerId": "a"},
        {"id": "x", "type": "arrow", "startBinding": {"elementId": "a"}, "endBinding": {"elementId": "b"}},
        {"id": "y", "type": "arrow", "startBinding": {"elementId": "a"}, "endBinding": None},
        {"id": "z", "type": "arrow"},
    ]},
]


class Ids:
    def __init__(self) -> None:
        self.count = 0

    def new_id(self) -> str:
        self.count += 1
        return f"id-{self.count:04}"


def texts() -> list[str]:
    rng = random.Random(7)
    generated = ["\n".join(rng.choices(FRAGMENTS, k=rng.randint(1, 9))) for _ in range(600)]
    return [*FRAGMENTS, *generated]


def main() -> None:
    cases = []
    for text in texts():
        cases.append(("answer", text, agent._answer_blocks(Ids(), text)))
        block = {"type": "paragraph", "data": {"text": text}}
        cases.append(("expand", block, agent._expand_block(Ids(), block)))
    for block in BLOCKS:
        cases.append(("normalize", block, agent._normalize_block(block)))
        cases.append(("render", block, agent._render_block(block)))
    for central, branches in MAPS:
        scene = build_mindmap(central, branches)
        cases.append(("mindmap", [central, branches], scene))
        cases.append(("describe", scene, describe_scene(scene)))
    cases.extend(("describe", scene, describe_scene(scene)) for scene in SCENES)
    lines = [json.dumps(case, ensure_ascii=False) for case in cases]
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"{len(lines)} vectors")


if __name__ == "__main__":
    main()
