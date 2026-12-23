"""Write sample files and what the Python extractor reads from them.

Usage: uv run python scripts/parity/extraction_fixtures.py
"""

from __future__ import annotations

import io
import json
import zipfile
from datetime import date, datetime, time, timedelta
from pathlib import Path

from cyberarche.adapters.outbound.extraction.files import FileExtractor
from docx import Document
from docx.enum.text import WD_BREAK
from openpyxl import Workbook

OUTPUT = Path(__file__).parents[2] / "crates/extraction/tests/fixtures"

CSV_CASES = {
    "plain.csv": b"Name,Age\nAlice,30\nBob,25\n",
    "bom.csv": "\ufeffName,Age\n\nAlice,30\n".encode(),
    "empty.csv": b"",
    "quotes.csv": b'a,"b, ""c""",d\r\n"line\none",x"y"z,"q"w\r\n,,\r\n  \r\n"open,1\n2',
    "ragged.csv": "a,b,c\n1\n1,2,3,4\n caf\u00e9 ,\u65e5\u672c\n".encode(),
    "latin.csv": b"caf\xe9,\xff\xfe\n",
}


def word() -> bytes:
    document = Document()
    document.add_heading("Title", level=0)
    for level in (1, 2, 3, 4):
        document.add_heading(f"Heading {level}", level=level)
    document.add_paragraph("Body text.")
    for style in ("List Bullet", "List Bullet 2", "List Number", "Quote", "Intense Quote"):
        document.add_paragraph(f"in {style}", style=style)
    document.add_paragraph("   ")
    mixed = document.add_paragraph("bold ")
    mixed.add_run("run\twith tab").bold = True
    mixed.add_run().add_break()
    mixed.add_run("after break")
    mixed.add_run().add_break(WD_BREAK.PAGE)
    mixed.add_run("after page")
    table = document.add_table(rows=4, cols=3)
    for row in range(4):
        for column in range(3):
            table.cell(row, column).text = f"{row}{column}"
    table.cell(0, 0).merge(table.cell(0, 1))
    table.cell(1, 0).merge(table.cell(3, 0))
    table.cell(2, 1).merge(table.cell(3, 2))
    table.cell(1, 2).add_paragraph("second line")
    document.add_paragraph("the end")
    document.add_table(rows=1, cols=2)
    return saved(document)


def workbook() -> bytes:
    book = Workbook()
    book.active.title = "Values"
    rows = [
        ["Name", "Value", "Note"],
        ["int", 3, None],
        ["float", 3.25, "x"],
        ["small", 1e-7, None],
        ["tenth", 0.1, None],
        ["negative", -12, None],
        ["million", 1234567890123, None],
        ["true", True, False],
        [None, None, None],
        ["date", date(2024, 2, 29), None],
        ["datetime", datetime(2024, 1, 2, 3, 4, 5), None],
        ["fraction", datetime(2024, 1, 2, 3, 4, 5, 250000), None],
        ["time", time(10, 30), None],
        ["duration", timedelta(days=1, hours=2, minutes=3), None],
        ["short", timedelta(minutes=90), None],
        ["old", datetime(1900, 1, 15), None],
        ["error", "#N/A", None],
        ["accents", "caf\u00e9 \u65e5\u672c", " spaced "],
        ["numeric text", "007", None],
        ["lines", "a\nb", None],
    ]
    for row in rows:
        book.active.append(row)
    book.create_sheet("Empty")
    offset = book.create_sheet("Offset")
    offset["C3"] = "c3"
    offset["E5"] = 5
    return saved(book)


def small_workbook() -> bytes:
    book = Workbook()
    for row in (["Item", "Qty"], ["Widget", 3]):
        book.active.append(row)
    return saved(book)


def saved(document) -> bytes:
    buffer = io.BytesIO()
    document.save(buffer)
    # Fixed timestamps, so that a new run gives the same files.
    result = io.BytesIO()
    with zipfile.ZipFile(buffer) as source, zipfile.ZipFile(result, "w") as target:
        for name in source.namelist():
            info = zipfile.ZipInfo(name)
            info.compress_type = zipfile.ZIP_DEFLATED
            target.writestr(info, source.read(name))
    return result.getvalue()


def pdf(text: str) -> bytes:
    content = f"BT /F1 12 Tf 72 720 Td ({text}) Tj ET"
    objects = [
        "<</Type/Catalog/Pages 2 0 R>>",
        "<</Type/Pages/Kids[3 0 R]/Count 1>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R"
        "/Resources<</Font<</F1 5 0 R>>>>>>",
        f"<</Length {len(content)}>>stream\n{content}\nendstream",
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
    ]
    file, offsets = "%PDF-1.4\n", []
    for number, body in enumerate(objects, 1):
        offsets.append(f"{len(file):010} 00000 n \n")
        file += f"{number} 0 obj\n{body}\nendobj\n"
    table = f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n{''.join(offsets)}"
    trailer = f"trailer<</Size {len(objects) + 1}/Root 1 0 R>>\nstartxref\n{len(file)}\n%%EOF"
    return (file + table + trailer).encode()


def without_ids(blocks: list[dict]) -> list[list]:
    return [[block["type"], block["data"]] for block in blocks]


def main() -> None:
    files = {
        **CSV_CASES,
        "word.docx": word(),
        "book.xlsx": workbook(),
        "stock.xlsx": small_workbook(),
        "hello.pdf": pdf("Hello CyberArche"),
        "plain.txt": b"# one\ntwo\n\n\n  three \n\n",
        "plain": b"no extension \xff",
        "NOTES.MD": b"# Title\n\n- item",
    }
    extractor = FileExtractor()
    expected = {}
    for name, content in files.items():
        (OUTPUT / name).write_bytes(content)
        blocks = extractor.extract_blocks(filename=name, content=content)
        expected[name] = {"blocks": without_ids(blocks)}
        if name.endswith((".csv", ".xlsx")):
            header, rows = extractor.extract_table(filename=name, content=content)
            expected[name]["table"] = [header, rows]
    text = json.dumps(expected, ensure_ascii=False, indent=1)
    (OUTPUT / "expected.json").write_text(text + "\n")


if __name__ == "__main__":
    main()
