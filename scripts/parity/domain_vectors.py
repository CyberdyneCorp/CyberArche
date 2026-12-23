"""Generate reference vectors for the Rust domain crate from the Python domain.

Usage: uv run python scripts/parity/domain_vectors.py
Output is deterministic. Remove together with the Python backend.
"""

from __future__ import annotations

import itertools
import json
import random
from datetime import UTC, datetime, timedelta
from pathlib import Path

from cyberarche.domain.collections import Filter, Sort, View, ViewKind, apply_view
from cyberarche.domain.documents import Document
from cyberarche.domain.errors import ValidationFailed
from cyberarche.domain.formula import evaluate_formula, validate_formula
from cyberarche.domain.agent_persona import looks_like_secret
from cyberarche.domain.connectors import slugify
from cyberarche.domain.markdown_blocks import markdown_to_blocks
from cyberarche.domain.rollup import ROLLUP_FUNCTIONS, aggregate
from cyberarche.domain.scheduled_agents import next_cron_time, validate_cron
from cyberarche.domain.snapshots import diff_blocks

OUT = Path(__file__).resolve().parents[2] / "crates/domain/tests/vectors"
NOW = datetime(2026, 1, 1, 9, 30, tzinfo=UTC)

PROPS: dict[str, object] = {
    "Int": 7, "Neg": -3, "Zero": 0, "Float": 2.5, "Big": 1e16, "Small": 0.00001,
    "Text": "Widget", "Num": "42", "Dec": "3.50", "Empty": "", "Quote": "it's",
    "Yes": True, "No": False, "Tags": ["a", "b"], "NoTags": [], "Date": "2026-01-11",
    "Stamp": "2026-01-11T10:00:00+02:00", "Uni": "Ünï ß",
}

HAND_WRITTEN = [
    # precedence and associativity
    "-2 ** 2", "2 ** -1", "2 ** 3 ** 2", "1 - 2 - 3", "10 / 4 * 2", "7 % -3", "-7 % 3",
    "-7.5 % 2", "7.5 % -2", "1 + 2 * 3", "(1 + 2) * 3", "not 1 == 2", "1 < 2 < 3",
    "3 > 2 > 2", "1 == 1.0 == True", "- - 1", "+True", "-True", "not not 0",
    # numbers
    "0x1F", "0b101", "0o17", "1_000", "1__0", "_1", "012", "00", "1.", ".5", "1e3", "1E-7",
    "1e400", "1e16", "123456789012345678", "0.1 + 0.2", "1/3", "1e22", "2.0", "1.5e300 * 1e10",
    "10 ** 400", "10.0 ** 400", "0 ** -1", "0.0 ** -1", "(-8) ** (1/3)", "(-8) ** 2.0", "1if 1 else 2",
    "1 if 1 else2", "3j", "...", 'b"x"', 'b"é"', "5 / 2", "4 / 2", "0.0 / 5", "-0.0",
    # rounding
    "round(2.5)", "round(3.5)", "round(2.675, 2)", "round(0.125, 2)", "round(7)", "round(1234, -2)",
    "round(1250, -2)", "round(1350, -2)", "round(-1250, -2)", "round(1234.5, -2)", "round(1.5, None)",
    'round("2.345", 2)', "round(5, 2.9)", 'round(5.55, "1")', "round(1.0)", "round(True)",
    # strings
    '"a" "b"', "'it' + \"'s\"", '"a" * 3', '3 * "ab"', '"a" * -1', '"a" + 1', '"a" < "b"', '"a" < 1',
    r'"tab\tnew\nline\x41\u00e9\101"', r'r"raw\n"', r'"\q"', '"""tri"ple"""', 'f"x"', 'u"x"', '"x', '"a\nb"',
    '"%s items" % 3', '"%d" % 3.7', '"%.2f" % 2.345', '"%s" % prop("Tags")', '"100%%" % 1', '"%d" % "x"',
    '"%s %s" % 1', '"plain" % 1', '"plain" % 0',
    # functions
    "min()", "max()", "min(1, 2.0)", "max(1, 1.0)", 'min("3", 2, "x")', "if(1, 2)", "if(1, 2, 3, 4)", "if(0, 2, 3)",
    "prop()", "abs()", 'abs("-3")', 'number(" 12 ")', 'number("1_000")', 'number("1e3")', 'number("inf")',
    'number("nan")', 'number("0x10")', "number(True)", 'number("1.50")', "length(12345)", "length(1.0)",
    "length(True)", 'contains("Hello", "ell")', 'contains(123, 2)', 'contains(prop("Tags"), "a")', "upper(None)",
    "lower(True)", "concat()", "concat(1, 2.0, None, True)", 'concat(prop("Tags"))', 'upper(prop("Uni"))',
    "min(1,2,)", "min(1,,2)", "min(,)", "(prop)('Int')", "prop('Int')('x')", "__formula_if__(1, 2, 3)",
    # dates
    "now()", "date(now())", 'date("2026-01-01")', 'date("20260102")', 'date("2026-W05-3")', 'date("2026-W05")',
    'date("2026-01-01T10")', 'date("2026-01-01 10:20:30.123456789")', 'date("2026-01-01T10:20Z")',
    'date("2026-01-01T10:20:30-05:30")', 'date("2026-02-30")', 'date("2026-1-1")', 'date("  2026-01-01 ")',
    'date("2026-01-01T")', 'date("2026-01-01T10:20:30,5")', 'date("2026-01-01T1020")', 'date("2026-01-01T25")',
    'date("2026-01-03") - date("2026-01-01")', 'now() - date("2026-01-01")', 'now() - date("2026-01-01T00:00Z")',
    '(date("2026-01-03") - date("2026-01-01")) * 1.5', '(date("2026-01-03") - date("2026-01-01")) / 2',
    '(date("2026-01-03") - date("2026-01-01")) / (date("2026-01-02") - date("2026-01-01"))',
    'now() + (date("2026-01-03") - date("2026-01-01"))', '-(date("2026-01-03T01:00") - date("2026-01-01"))',
    'date("2026-01-01") == now()', 'date("2026-01-01") < now()', 'now() > date("2025-01-01T00:00Z")',
    'days_between(prop("Stamp"), now())', 'days_between("x", now())', "days_between(now())", 'concat(now())',
    'concat(date("2026-01-01T10:20:30.5"))', "not now()", 'now() == prop("Date")',
    # layout
    " 1", "1 ", "1\n", "1\n2", "(1 +\n 2)", "1 # note", "# only", "", "   ", "\t1", "(1)\n\n", "1 + \\\n 2",
    # rejected
    "a", "x[0]", "x.y", "lambda: 1", "[1]", "(1, 2)", "()", "{}", "{1}", "{1: 2}", "foo(1)", "round(1, n=2)", "prop(*x)",
    "1 // 2", "1 << 2", "1 & 2", "1 | 2", "1 ^ 2", "~1", "1 @ 2", "1 in 2", "1 is 2", "1 not in 2", "x := 1", "(x := 1)",
    "1;2", "1 +", "+", "* 2", "1 2", "(1", "1)", "1 if 2", "if 1 else 2", "if", "if()", "else", "and", "not", "a = 1",
    "1 = 2", "min(1 for x in y)", "await x", "yield", "1 or foo", "0 and foo", "1 and foo", "$", "?", "!", "1 ! 2", "`1`",
    "True(1)", "None(1)", '"x"(1)', "1(2)", "prop(if)", "é", "1 <> 2", "1 if 1 else 2 if 0 else 3", "0 if 0 else 0 or 5",
]

ATOMS = ["0", "1", "2", "3", "-4", "0.5", "2.0", '"ab"', '"5"', '""', "True", "False", "None"] + [
    f'prop("{name}")' for name in PROPS
] + ['prop("Missing")', "now()", 'date("2026-01-03")', 'date("2026-01-03T00:00Z")']
BINARY = ["+", "-", "*", "/", "%", "**", "==", "!=", "<", "<=", ">", ">=", "and", "or"]


def _random_expr(rng: random.Random, depth: int) -> str:
    if depth == 0 or rng.random() < 0.25:
        return rng.choice(ATOMS)
    sub = lambda: _random_expr(rng, depth - 1)  # noqa: E731
    kind = rng.randrange(8)
    if kind < 4:
        return f"{sub()} {rng.choice(BINARY)} {sub()}"
    if kind == 4:
        return f"({sub()})"
    if kind == 5:
        return f"{rng.choice(['-', '+', 'not '])}({sub()})"
    if kind == 6:
        return f"({sub()} if {sub()} else {sub()})"
    name = rng.choice(["if", "round", "abs", "min", "max", "number", "date", "days_between",
                       "concat", "length", "contains", "lower", "upper"])
    return f"{name}({', '.join(sub() for _ in range(rng.randint(1, 3)))})"


def _expressions() -> list[str]:
    rng = random.Random(20260101)
    pairs = [f"{a} {op} {b}" for a, op, b in itertools.product(ATOMS, BINARY, ATOMS)]
    generated = [_random_expr(rng, 3) for _ in range(4000)]
    return list(dict.fromkeys(HAND_WRITTEN + pairs + generated))


def _huge(expr: str) -> bool:
    """Towers of powers that Python would take minutes (or gigabytes) to compute."""
    return expr.count("**") > 1 and expr not in HAND_WRITTEN


def _tagged(value: object) -> list:
    if isinstance(value, (bytes, complex, type(...))):
        return ["NoneType", "None"]  # literals with no formula meaning
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) >= 2**127:
        # Rust continues as a float past 128 bits.
        try:
            return ["float", repr(float(value))]
        except OverflowError:
            return ["NoneType", "None"]
    if isinstance(value, timedelta):
        return ["timedelta", str(value)]
    return [type(value).__name__, str(value)]


def _formula_vectors() -> list[dict]:
    vectors = []
    for expr in _expressions():
        if _huge(expr):
            continue
        try:
            validate_formula(expr)
            valid = True
        except ValidationFailed:
            valid = False
        try:
            result: object = _tagged(evaluate_formula(expr, PROPS.get, now=NOW))
        except ValidationFailed:
            result = "unsupported"
        vectors.append({"expr": expr, "valid": valid, "result": result})
    return vectors


VALUES: list[object] = [
    None, "", "a", "B", "b", "10", "9", " 7 ", "1_0", "nan", "inf", 10, 9, 9.0, 9.5, -1, 0, 0.1, 0.2, 0.3, 1e16,
    1e-5, 12345678901234567890, True, False, [], ["a"], ["a", 1, None, 2.0], ["it's", 'q"'], "True", "None", "1.0",
    "2026-01-01", "2026-01-01T00:00:00Z", "2025-12-31T23:00:00-05:00", "20260102", "Ünï", "Straße",
]


def _rollup_vectors() -> list[dict]:
    rng = random.Random(7)
    lists: list[list[object]] = [[], *([v] for v in VALUES)]
    lists += [rng.choices(VALUES, k=rng.randint(2, 6)) for _ in range(600)]
    lists += [[rng.uniform(-1e3, 1e3) for _ in range(8)] for _ in range(100)]
    vectors = []
    for values in lists:
        for function in sorted(ROLLUP_FUNCTIONS) + ["unknown"]:
            try:
                result: object = _tagged(aggregate(function, values))
            except TypeError:  # dates with and without offset cannot be ordered
                result = "error"
            vectors.append({"function": function, "values": values, "result": result})
    return vectors


def _row(index: int, value: object) -> Document:
    return Document(
        id=str(index), workspace_id="w", tenant_id="t", title=f"Row {index % 5}", parent_id=None,
        position=index, created_by="u", created_at=NOW, updated_at=NOW, properties={"p": value},
    )


def _view_vectors() -> list[dict]:
    rows = [_row(i, v) for i, v in enumerate(VALUES) if v != "nan"]
    views: list[tuple[list, list]] = [([], [[p, d]]) for p in ("p", "__title__", "x") for d in ("asc", "desc")]
    views += [([], [["__title__", a], ["p", b]]) for a in ("asc", "desc") for b in ("asc", "desc")]
    ops = ["eq", "neq", "contains", "gt", "lt", "is_empty", "not_empty", "bogus"]
    views += [([["p", op, v]], []) for op in ops for v in VALUES]
    views += [([["p", "not_empty", None], ["p", "gt", 5]], [["p", "desc"]])]
    vectors = []
    for filters, sorts in views:
        view = View(id="v", name="V", kind=ViewKind.TABLE, filters=tuple(Filter(*f) for f in filters),
                    sorts=tuple(Sort(*s) for s in sorts))
        vectors.append({"filters": filters, "sorts": sorts, "ids": [d.id for d in apply_view(rows, view)]})
    return [{"rows": [[d.id, d.title, d.properties["p"]] for d in rows]}, *vectors]


MARKDOWN = [
    "# One", "###### Six ##", "####### Seven", "#none", "  ## Indented", "- a", "* b", "+ c", "-", "- ", "- [ ] t",
    "- [x] d", "- [X] D", "- [y] n", "* [ ]", "1. a", "2) b", "3 c", "12.x", "> q", ">q", ">", "> > nested", "---",
    "***", "___", "----", "```", "```py", "``` Mermaid ", "````", "text", "  text  ", "a | b", "| a | b |",
    "|---|---|", "--- | :-:", "-", "|", "| |", ":--", "![a](u)", "![ a ]( u )", "![](u)", "![a](u) x", "", "   ",
    "\ttab", "Ünï", "\r", "a\r",
]
CRONS = [
    "* * * * *", "0 9 * * 1-5", "*/15 * * * *", "0 0 1 * *", "0 0 29 2 *", "0 0 30 2 *", "5,10-20/5 3 * * 0",
    "59 23 31 12 *", "0 0 31 * 6", "10/5 * * * *", "0-0 * * * *", "* * * *", "* * * * * *", "", "60 * * * *",
    "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * 7", "*/0 * * * *", "5-1 * * * *", "1,2,3 4 5 6 *",
    "a * * * *", "*/x * * * *", "1- * * * *", ", * * * *", "-1 * * * *", "  0   9 *  * *  ",
]
STARTS = [NOW, datetime(2026, 2, 28, 23, 59, 59, 999999, tzinfo=UTC), datetime(2027, 12, 31, 23, 59, tzinfo=UTC)]


def _markdown_vectors() -> list[dict]:
    rng = random.Random(11)
    texts = MARKDOWN + ["\n".join(rng.choices(MARKDOWN, k=rng.randint(2, 9))) for _ in range(5000)]
    vectors = []
    for text in texts:
        ids = itertools.count()
        blocks = markdown_to_blocks(text, lambda ids=ids: f"b{next(ids)}")
        vectors.append({"text": text, "blocks": blocks})
    return vectors


def _cron_result(expr: str, start: datetime) -> str | None:
    try:
        validate_cron(expr)
        return next_cron_time(expr, start).isoformat()
    except (ValidationFailed, ValueError):
        return None


def _misc_vectors() -> list[dict]:
    vectors = [{"cron": e, "after": s.isoformat(), "next": _cron_result(e, s)} for e in CRONS for s in STARTS]
    for name in ["My Server", "  A--B  ", "é", "Ünï X", "a_b.c", "---", "", "İx", "a  -  b", "K"]:
        try:
            vectors.append({"name": name, "slug": slugify(name)})
        except ValidationFailed:
            vectors.append({"name": name, "slug": None})
    secrets = ["sk-" + "a" * 16, "sk-short", "AKIA" + "A" * 16, "-----BEGIN RSA PRIVATE KEY-----", "ghp_" + "a" * 20,
               "xghp_" + "a" * 20, "cak_" + "a" * 20, "Password: x", "the token was", "api-key=1", "TOKEN =", "éapi_key: z",
               "eyJ" + ".".join(["a" * 10] * 3), "plain note"]
    vectors += [{"secret_text": text, "secret": looks_like_secret(text)} for text in secrets]
    rng = random.Random(3)
    data = [{"text": "a"}, {"text": "b"}, {"source": "s"}, {"text": 1, "url": "u"}, {}, None, {"n": 1}, {"n": 1.0}]
    for _ in range(300):
        old, new = ([{"id": rng.choice("abcd"), "type": "p", "data": rng.choice(data)} for _ in range(rng.randint(0, 4))]
                    for _ in range(2))
        diff = diff_blocks(old, new)
        vectors.append({"old": old, "new": new, "diff": [diff.added, diff.removed, diff.modified]})
    return vectors


def _write(name: str, vectors: list[dict]) -> None:
    lines = [json.dumps(v, ensure_ascii=False, allow_nan=False) for v in vectors]
    (OUT / name).write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"{name}: {len(vectors)}")


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    _write("formulas.jsonl", _formula_vectors())
    _write("rollups.jsonl", _rollup_vectors())
    _write("views.jsonl", _view_vectors())
    _write("markdown.jsonl", _markdown_vectors())
    _write("misc.jsonl", _misc_vectors())
