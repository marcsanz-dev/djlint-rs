"""Draw the images of the README.

    python tools/make_images.py

Writes assets/*.svg, each for GitHub's light and dark themes where it matters.
The demo shows what the release build of djlint-rs prints for DEMO; the times
of the chart are those of tools/bench.py, copied into TIMES.
"""

from __future__ import annotations

import re
import subprocess
import sys
import tempfile
from html import escape
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
RUST = ROOT / "target" / "release" / ("djlint-rs.exe" if sys.platform == "win32" else "djlint-rs")

SANS = "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'Noto Sans', Helvetica, Arial, sans-serif"
MONO = "ui-monospace, SFMono-Regular, 'SF Mono', Menlo, Consolas, 'Liberation Mono', monospace"
THEMES = {
    "light": {"text": "#1f2328", "muted": "#59636e", "bar": "#afb8c1", "accent": "#f47230", "line": "#d1d9e0"},
    "dark": {"text": "#f0f6fc", "muted": "#9198a1", "bar": "#656c76", "accent": "#e76624", "line": "#3d444d"},
}

# What ran, the seconds djLint and djlint-rs took, and how many times faster
# that is, from the times before rounding.
TIMES = [
    ("Lint 869 templates", 5.4, 0.20, 26),
    ("Check formatting, 869", 6.8, 0.26, 26),
    ("Lint 8,690 templates", 19.7, 1.8, 11),
    ("Check formatting, 8,690", 30.1, 2.2, 13),
]

DEMO = """{% block content %}
<div class="card"><h1>{{user.name}}</h1>
<img src="avatar.png">
{% if user.is_staff %}
<p>Staff</p>
{% endif %}</div>
{% endblock %}
"""


def svg(width: int, height: int, label: str, body: list[str]) -> str:
    return "\n".join([
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" '
        f'role="img" aria-label="{escape(label, quote=True)}">',
        *body,
        "</svg>",
        "",
    ])


def text(x: float, y: float, words: str, fill: str, size: float = 14, extra: str = "", font: str = SANS) -> str:
    return f'<text x="{x:g}" y="{y:g}" font-family="{font}" font-size="{size:g}" fill="{fill}"{extra}>{escape(words)}</text>'


def banner(theme: dict[str, str]) -> str:
    """The name, beside a template tag with a bolt in it."""
    bold = ' font-weight="700" letter-spacing="-1.5"'
    return svg(400, 104, "djlint-rs", [
        '<g transform="translate(-52 -13)">',
        f'<rect x="60" y="21" width="88" height="88" rx="20" fill="{theme["accent"]}"/>',
        '<g fill="none" stroke="#ffffff" stroke-width="6" stroke-linecap="round" stroke-linejoin="round">',
        '<path d="M88 43c-8 0-9 4-9 10v5c0 5-2 7-6 7c4 0 6 2 6 7v5c0 6 1 10 9 10"/>',
        '<path d="M120 43c8 0 9 4 9 10v5c0 5 2 7 6 7c-4 0-6 2-6 7v5c0 6-1 10-9 10"/>',
        "</g>",
        '<path d="M108 45L94 68h9l-3 17l14-23h-9z" fill="#ffffff"/>',
        text(172, 84, "djlint-rs", theme["text"], 62, bold + ' textLength="270" lengthAdjust="spacingAndGlyphs"'),
        "</g>",
    ])


def benchmark(theme: dict[str, str]) -> str:
    left, right, top, row = 214, 700, 52, 58
    scale = (right - left) / 30
    height = top + row * len(TIMES) + 8
    body = [
        f'<rect x="{left}" y="13" width="12" height="12" rx="3" fill="{theme["bar"]}"/>',
        text(left + 18, 24, "djLint", theme["muted"], 13),
        f'<rect x="{left + 78}" y="13" width="12" height="12" rx="3" fill="{theme["accent"]}"/>',
        text(left + 96, 24, "djlint-rs", theme["muted"], 13),
        text(right + 100, 24, "seconds, shorter is better", theme["muted"], 13, ' text-anchor="end"'),
    ]
    for i, (name, old, new, faster) in enumerate(TIMES):
        y = top + row * i
        body.append(text(left - 14, y + 25, name, theme["text"], 14, ' text-anchor="end"'))
        for seconds, colour, dy in ((old, theme["bar"], 0), (new, theme["accent"], 20)):
            width = max(seconds * scale, 3)
            radius = min(4, width / 2)
            body.append(
                f'<path d="M{left} {y + dy}h{width - radius:.1f}a{radius:g} {radius:g} 0 0 1 {radius:g} {radius:g}'
                f'v{18 - 2 * radius:g}a{radius:g} {radius:g} 0 0 1 -{radius:g} {radius:g}h-{width - radius:.1f}z" fill="{colour}"/>'
            )
        body.append(text(left + old * scale + 8, y + 14, f"{old:g} s", theme["muted"], 13))
        body.append(text(left + max(new * scale, 3) + 8, y + 34, f"{new:.2f} s" if new < 1 else f"{new:g} s", theme["text"], 13, ' font-weight="600"'))
        body.append(text(left + max(new * scale, 3) + 56, y + 34, f"{faster}x faster", theme["muted"], 13))
    body.append(f'<path d="M{left} {top - 6}V{height - 14}" stroke="{theme["line"]}"/>')
    return svg(820, height, "Seconds to lint and check templates: " + "; ".join(
        f"{name}: djLint {old:g}, djlint-rs {new:g}" for name, old, new, _ in TIMES), body)


# The demo is dark on both themes, as a terminal is.
SCREEN = {"back": "#0d1117", "panel": "#161b22", "line": "#30363d", "text": "#e6edf3", "muted": "#8b949e",
          "tag": "#7ee787", "block": "#d2a8ff", "value": "#ffa657", "string": "#a5d6ff", "code": "#ff7b72"}
CHAR = 7.4
LINE = 21


def runs(line: str) -> list[tuple[int, str, str]]:
    """The coloured pieces of a line of a template: column, text, colour."""
    pattern = re.compile(r"(?P<block>{%.*?%})|(?P<value>{{.*?}})|(?P<string>\"[^\"]*\")|(?P<tag></?[\w-]+|/?>)|(?P<text>[^{<>\"]+|.)")
    return [(m.start(), m[0], SCREEN[m.lastgroup]) for m in pattern.finditer(line) if m[0].strip()]


def mono(x: float, y: float, column: int, words: str, colour: str, extra: str = "") -> str:
    # the length is given, so that any font keeps the columns
    lead = len(words) - len(words.lstrip())
    words, column = words.strip(), column + lead
    length = f' textLength="{len(words) * CHAR:.1f}" lengthAdjust="spacingAndGlyphs" xml:space="preserve"{extra}'
    return text(x + column * CHAR, y, words, colour, 12.5, length, MONO)


def panel(x: int, y: int, width: int, height: int, title: str) -> list[str]:
    return [
        f'<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="8" fill="{SCREEN["panel"]}" stroke="{SCREEN["line"]}"/>',
        text(x + 16, y + 24, title, SCREEN["muted"], 12.5, ' font-weight="600"'),
    ]


def demo() -> str:
    with tempfile.TemporaryDirectory() as folder:
        page = Path(folder) / "card.html"
        page.write_text(DEMO, "utf-8")
        flags = ["--profile", "django", "--quiet"]
        found = subprocess.run([RUST, "card.html", *flags, "--lint"], cwd=folder, capture_output=True, encoding="utf-8", check=False).stdout
        subprocess.run([RUST, "card.html", *flags, "--reformat"], cwd=folder, capture_output=True, check=False)
        after = page.read_text("utf-8").splitlines()
    before = DEMO.splitlines()
    findings = [line for line in found.splitlines() if re.match(r"[A-Z]\d{3} ", line)]
    assert findings, found

    tall = 46 + LINE * max(len(before), len(after))
    below = 20 + tall + 16
    height = below + 52 + LINE * len(findings) + 24
    body = [f'<rect width="880" height="{height}" rx="12" fill="{SCREEN["back"]}"/>']
    body += panel(20, 20, 412, tall, "Before")
    body += panel(448, 20, 412, tall, "After djlint-rs --reformat")
    for x, lines in ((36, before), (464, after)):
        for i, line in enumerate(lines):
            body += [mono(x, 20 + 50 + LINE * i, *run) for run in runs(line)]
    body += panel(20, below, 840, height - below - 20, "")
    body.append(mono(36, below + 28, 0, "$", SCREEN["muted"]))
    body.append(mono(36, below + 28, 2, "djlint-rs card.html --profile django", SCREEN["text"]))
    for i, line in enumerate(findings):
        code, place, rest = line.split(" ", 2)
        y = below + 56 + LINE * i
        body += [mono(36, y, 0, code, SCREEN["code"]), mono(36, y, 5, place, SCREEN["muted"]), mono(36, y, 11, rest, SCREEN["text"])]
    return svg(880, height, "A template before and after formatting, and what the linter says of it", body)


def main() -> None:
    ASSETS.mkdir(exist_ok=True)
    for name, theme in THEMES.items():
        (ASSETS / f"banner-{name}.svg").write_text(banner(theme), "utf-8", newline="\n")
        (ASSETS / f"benchmark-{name}.svg").write_text(benchmark(theme), "utf-8", newline="\n")
    (ASSETS / "demo.svg").write_text(demo(), "utf-8", newline="\n")


if __name__ == "__main__":
    main()
