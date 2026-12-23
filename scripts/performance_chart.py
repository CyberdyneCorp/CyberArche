"""Draw the charts in the README from the tables in `docs/performance.md`.

Writes `docs/images/performance-{light,dark}.svg`. Run it after changing the
numbers: python3 scripts/performance_chart.py
"""

from __future__ import annotations

import re
from pathlib import Path

DOCS = Path(__file__).resolve().parents[1] / "docs"
WIDTH, HEIGHT = 880, 500
LABELS, BAR, BAR_GAP = 172, 13, 2
THEMES = {
    "light": {"surface": "#ffffff", "ink": "#191919", "muted": "#666666", "axis": "#c2c2c2",
              "Python": "#257de0", "Rust": "#f47230"},
    "dark": {"surface": "#191919", "ink": "#efefef", "muted": "#9c9c9c", "axis": "#474747",
             "Python": "#338ced", "Rust": "#e76624"},
}  # fmt: skip
Rows = dict[str, dict[str, float]]


def table(title: str) -> Rows:
    """The numbers of the table with this heading, by row and backend."""
    text = (DOCS / "performance.md").read_text()
    body = re.search(rf"\| {title} \| Python \| Rust \|\n\|[-|]+\|\n((?:\|.*\n)+)", text)
    if body is None:
        raise SystemExit(f"docs/performance.md has no table {title!r}")
    rows = [[cell.strip() for cell in line.split("|")[1:4]] for line in body[1].splitlines()]
    return {
        name.replace("`", ""): {
            "Python": float(re.match(r"[\d.]+", python)[0]),
            "Rust": float(re.match(r"[\d.]+", rust)[0]),
        }
        for name, python, rust in rows
    }


def text(x: float, y: float, content: str, style: str, anchor: str = "start") -> str:
    return f'<text x="{x:.1f}" y="{y:.1f}" class="{style}" text-anchor="{anchor}">{content}</text>'


def bar(x: float, y: float, width: float, series: str) -> str:
    """Square at the baseline, rounded at the end."""
    r = min(4, width / 2)
    path = (f"M{x},{y}h{width - r:.1f}a{r},{r} 0 0 1 {r},{r}v{BAR - 2 * r}"
            f"a{r},{r} 0 0 1 -{r},{r}h-{width - r:.1f}z")  # fmt: skip
    return f'<path class="{series}" d="{path}"/>'


def panel(x: float, y: float, width: float, titles: tuple[str, str], rows: Rows, unit: str) -> str:
    title, subtitle = titles
    parts = [text(x, y, title, "title"), text(x, y + 20, subtitle, "muted")]
    start, top = x + LABELS, y + 38
    scale = (width - LABELS - 74) / max(max(values.values()) for values in rows.values())
    step = len(next(iter(rows.values()))) * (BAR + BAR_GAP) + 14
    for number, (name, values) in enumerate(rows.items()):
        row = top + number * step
        middle = row + (step - 14 - BAR_GAP) / 2 + 4.5
        parts.append(text(start - 10, middle, name, "label", "end"))
        for index, (series, value) in enumerate(values.items()):
            place = row + index * (BAR + BAR_GAP)
            length = value * scale
            parts.append(bar(start, place, length, series))
            parts.append(text(start + length + 6, place + 11, f"{value:g}{unit}", "value"))
    end = top + len(rows) * step - 10
    parts.append(f'<path class="axis" d="M{start},{top - 4}V{end}"/>')
    return "\n".join(parts)


def legend(x: float, y: float) -> str:
    return "\n".join(
        f'<rect class="{series}" x="{x + index * 80}" y="{y - 10}" width="12" height="12" rx="3"/>'
        + text(x + index * 80 + 18, y, series, "label")
        for index, series in enumerate(("Python", "Rust"))
    )


def draw(theme: dict[str, str]) -> str:
    memory, cpu, throughput = map(table, ("Memory", "CPU per request", "Throughput"))
    gain = {name: {"Rust": round(row["Rust"] / row["Python"])} for name, row in throughput.items()}
    saved = round(memory["Idle api"]["Python"] / memory["Idle api"]["Rust"])
    half = WIDTH / 2 - 36
    font = 'font-family="system-ui, -apple-system, Segoe UI, sans-serif"'
    description = (f"The idle API needs {saved} times less memory in Rust. Throughput is "
                   f"{min(g['Rust'] for g in gain.values())} to "
                   f"{max(g['Rust'] for g in gain.values())} times higher.")  # fmt: skip
    styles = "".join(f".{s}{{fill:{theme[s]}}}" for s in ("Python", "Rust"))
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {HEIGHT}" role="img" {font}>
<title>Rust and Python backend compared</title>
<desc>{description}</desc>
<style>{styles}
.title{{fill:{theme["ink"]};font-size:16px;font-weight:600}}
.label,.value{{fill:{theme["ink"]};font-size:12.5px}}
.muted{{fill:{theme["muted"]};font-size:12.5px}}
.axis{{stroke:{theme["axis"]};fill:none}}
</style>
<rect width="{WIDTH}" height="{HEIGHT}" rx="8" fill="{theme["surface"]}"/>
{legend(24, 34)}
{panel(24, 78, half, ("Memory", "MB per process, less is better"), memory, "")}
{panel(WIDTH / 2 + 12, 78, half, ("CPU per request", "Milliseconds, less is better"), cpu, "")}
{panel(24, 336, WIDTH - 48, ("Throughput", "Rust requests per second, as a multiple of Python"), gain, "×")}
</svg>
"""


def main() -> None:
    images = DOCS / "images"
    images.mkdir(exist_ok=True)
    for name, theme in THEMES.items():
        (images / f"performance-{name}.svg").write_text(draw(theme))


if __name__ == "__main__":
    main()
