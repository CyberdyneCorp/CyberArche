"""Match every Python test to its Rust counterpart.

`tests/test_X.py::test_Y` is ported when a Rust test function `Y` exists in a file
`X.rs` below `crates/*/tests`. `test_manifest.toml` covers the rest: a test ported
under another name or checked in another way, with the reason.

Prints progress and fails on a stale manifest entry. With `--strict`, which the
cut-over needs, it also fails while any Python test is unmatched.
"""

from __future__ import annotations

import ast
import re
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = Path(__file__).with_name("test_manifest.toml")
RUST_TEST = re.compile(
    r"#\[(?:tokio::)?test(?:\([^)]*\))?\]\s*(?:#\[[^\]]*\]\s*)*(?:async )?fn (\w+)"
)


def python_tests() -> set[str]:
    found = set()
    for path in (ROOT / "tests").rglob("test_*.py"):
        for node in ast.walk(ast.parse(path.read_text())):
            is_function = isinstance(node, ast.FunctionDef | ast.AsyncFunctionDef)
            if is_function and node.name.startswith("test_"):
                found.add(f"{path.stem.removeprefix('test_')}::{node.name[5:]}")
    return found


def rust_tests() -> set[str]:
    return {
        f"{path.stem}::{name}"
        for path in (ROOT / "crates").glob("*/tests/**/*.rs")
        for name in RUST_TEST.findall(path.read_text())
    }


def manifest() -> dict[str, dict[str, str]]:
    content = tomllib.loads(MANIFEST.read_text())
    mapped = dict(content.get("tests", {}))
    for group in content.get("groups", []):
        mapped |= {f"{group['module']}::{name}": group for name in group["tests"]}
    return mapped


def report(python: set[str], missing: set[str]) -> None:
    totals: dict[str, list[int]] = defaultdict(lambda: [0, 0])
    for test in python:
        module = totals[test.split("::")[0]]
        module[0] += test not in missing
        module[1] += 1
    for module, (done, total) in sorted(totals.items()):
        print(f"{done:4}/{total:<4} {module}")
    print(f"{len(python) - len(missing)} of {len(python)} Python tests ported")


def main() -> int:
    python, rust = python_tests(), rust_tests()
    mapped = manifest()
    stale = [
        f"{test} -> {entry.get('rust')}"
        for test, entry in mapped.items()
        if test not in python or entry.get("rust") not in rust or not entry.get("reason")
    ]
    missing = python - rust - mapped.keys()
    report(python, missing)
    for entry in stale:
        print(f"stale manifest entry: {entry}", file=sys.stderr)
    strict = "--strict" in sys.argv[1:]
    if strict:
        for test in sorted(missing):
            print(f"not ported: {test}", file=sys.stderr)
    return int(bool(stale) or (strict and bool(missing)))


if __name__ == "__main__":
    sys.exit(main())
