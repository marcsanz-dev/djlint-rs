"""Write the pages of docs/ that come from the program: the rules and the options.

    python tools/make_docs.py            # write docs/rules.md and docs/options.md
    python tools/make_docs.py --check    # fail if they are out of date

Every rule has an example that it reports and one that it doesn't. Both are run
through djlint-rs first, so the page cannot show an example that is wrong.
"""

import argparse
import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
BINARY = Path(
    os.environ.get("DJLINT_RS")
    or ROOT / "target" / "release" / ("djlint-rs.exe" if os.name == "nt" else "djlint-rs")
)

HEAD = "<!-- Written by tools/make_docs.py: change that, not this file. -->\n"

FAMILIES = [
    ("H", "HTML", "They run under every profile, and without one. `angular` leaves out H012 and H026."),
    ("T", "Template syntax", "They run under every profile but `html` and `mako`."),
    ("D", "Django", "They run under the `django` profile."),
    ("J", "Jinja", "They run under the `jinja` profile."),
]
PROFILES = {"H": "html", "T": "django", "D": "django", "J": "jinja"}

PAGE = "<!DOCTYPE html>\n<html{}>\n<head>\n{}</head>\n<body></body>\n</html>"
TITLE = "    <title>Shop</title>\n"
ABOUT = '    <meta name="description" content="A shop">\n'

# code: (an example it reports, one it doesn't)
EXAMPLES = {
    "H005": ("<!DOCTYPE html>\n<html>\n</html>", '<!DOCTYPE html>\n<html lang="en">\n</html>'),
    "H006": (
        '<img src="cat.png" alt="A cat">',
        '<img src="cat.png" alt="A cat" width="120" height="80">',
    ),
    "H007": ('<html lang="en">\n</html>', '<!DOCTYPE html>\n<html lang="en">\n</html>'),
    "H008": ("<p class='intro'>Hello</p>", '<p class="intro">Hello</p>'),
    "H009": ("<P>Hello</P>", "<p>Hello</p>"),
    "H010": ('<p CLASS="intro">Hello</p>', '<p class="intro">Hello</p>'),
    "H011": ("<p class=intro>Hello</p>", '<p class="intro">Hello</p>'),
    "H012": ('<p class = "intro">Hello</p>', '<p class="intro">Hello</p>'),
    "H013": ('<img src="cat.png">', '<img src="cat.png" alt="A cat">'),
    "H014": ("<p>One</p>\n\n\n\n<p>Two</p>", "<p>One</p>\n\n<p>Two</p>"),
    "H015": ("<h1>News</h1><p>Today</p>", "<h1>News</h1>\n<p>Today</p>"),
    "H016": (PAGE.format(' lang="en"', ABOUT), PAGE.format(' lang="en"', TITLE + ABOUT)),
    "H017": ("<br>", "<br />"),
    "H018": ("<br />", "<br>"),
    "H019": (
        '<a href="javascript:save()">Save</a>',
        '<button type="button" onclick="save()">Save</button>',
    ),
    "H020": ("<div></div>", "<div>Hello</div>"),
    "H021": ('<p style="color: red">Hello</p>', '<p class="warning">Hello</p>'),
    "H022": (
        '<a href="http://example.com">Example</a>',
        '<a href="https://example.com">Example</a>',
    ),
    "H023": ("<p>Caf&eacute;</p>", "<p>Café</p>"),
    "H024": (
        '<script type="text/javascript" src="shop.js"></script>',
        '<script src="shop.js"></script>',
    ),
    "H025": ("<div>\n    <p>Hello\n</div>", "<div>\n    <p>Hello</p>\n</div>"),
    "H026": ('<p class="">Hello</p>', "<p>Hello</p>"),
    "H029": ('<form method="POST"></form>', '<form method="post"></form>'),
    "H030": (PAGE.format(' lang="en"', TITLE), PAGE.format(' lang="en"', TITLE + ABOUT)),
    "H033": ('<form action=" /search "></form>', '<form action="/search"></form>'),
    "H036": ("<p>One</p>\n<br>\n<br>\n<p>Two</p>", "<p>One</p>\n<p>Two</p>"),
    "H037": (
        '<p class="intro" class="big">Hello</p>',
        '<p class="intro big">Hello</p>',
    ),
    "H041": (
        "{% block body %}\n    <div>\n{% endblock %}\n{% block footer %}\n    </div>\n{% endblock %}",
        "{% block body %}\n    <div>Hello</div>\n{% endblock %}\n{% block footer %}\n{% endblock %}",
    ),
    "H042": (
        '<label for="mail">Email</label>\n<input id="email">',
        '<label for="email">Email</label>\n<input id="email">',
    ),
    "H043": ("<button>Save</button>", '<button type="submit">Save</button>'),
    "H044": (
        "<table>\n    <thead>\n        <tr><th>Name</th><td>Price</td></tr>\n    </thead>\n</table>",
        "<table>\n    <thead>\n        <tr><th>Name</th><th>Price</th></tr>\n    </thead>\n</table>",
    ),
    "H045": (
        '<iframe src="map.html"></iframe>',
        '<iframe src="map.html" title="Map"></iframe>',
    ),
    "H046": ('<div tabindex="3">Menu</div>', '<div tabindex="0">Menu</div>'),
    "H047": (
        '<a href="/cart" aria-hidden="true">Cart</a>',
        '<a href="/cart">Cart</a>',
    ),
    "H048": (
        '<input id="q" aria-labeledby="q-label">',
        '<input id="q" aria-labelledby="q-label">',
    ),
    "H049": (
        '<meta name="viewport" content="width=device-width, user-scalable=no">',
        '<meta name="viewport" content="width=device-width, initial-scale=1">',
    ),
    "H050": ("<center>Hello</center>", '<p class="centered">Hello</p>'),
    "H051": ('<div role="buton">Save</div>', '<div role="button">Save</div>'),
    "H052": (
        '<meta http-equiv="refresh" content="30">',
        '<a href="">Reload</a>',
    ),
    "H053": (
        '<p id="note">One</p>\n<p id="note">Two</p>',
        '<p id="note-1">One</p>\n<p id="note-2">Two</p>',
    ),
    "H054": (
        '<a href="/cart"><button type="button">Cart</button></a>',
        '<a href="/cart" class="button">Cart</a>',
    ),
    "H055": (
        '<!DOCTYPE html>\n<html lang="english">\n</html>',
        '<!DOCTYPE html>\n<html lang="en">\n</html>',
    ),
    "H056": ('<img src="" alt="A cat">', '<img src="cat.png" alt="A cat">'),
    "H057": (
        '<video src="cat.mp4" controls></video>',
        '<video src="cat.mp4" controls>\n    <track kind="captions" src="cat.vtt">\n</video>',
    ),
    "T001": ("{{user.name}}", "{{ user.name }}"),
    "T002": ("{% extends 'base.html' %}", '{% extends "base.html" %}'),
    "T003": (
        "{% block body %}\n    <p>Hello</p>\n{% endblock %}",
        "{% block body %}\n    <p>Hello</p>\n{% endblock body %}",
    ),
    "T027": ('{% include "menu.html %}', '{% include "menu.html" %}'),
    "T028": (
        '<a href="{% if shop %}/shop{% endif %}">Shop</a>',
        '<a href="{%- if shop -%}/shop{%- endif -%}">Shop</a>',
    ),
    "T032": ("{%  if user %}Hello{% endif %}", "{% if user %}Hello{% endif %}"),
    "T034": ("{% if user }%Hello{% endif %}", "{% if user %}Hello{% endif %}"),
    "T038": ("{% if user %}\n    <p>Hello</p>", "{% if user %}\n    <p>Hello</p>\n{% endif %}"),
    "T039": ("{% if user\n<p>Hello</p>", "{% if user %}\n    <p>Hello</p>\n{% endif %}"),
    "T040": ("{% extends %}", '{% extends "base.html" %}'),
    "T041": (
        '<p>Hello</p>\n{% extends "base.html" %}',
        '{% extends "base.html" %}\n{% block body %}<p>Hello</p>{% endblock %}',
    ),
    "T042": (
        '{% extends "base.html" %}\n<p>Hello</p>',
        '{% extends "base.html" %}\n{% block body %}<p>Hello</p>{% endblock %}',
    ),
    "T043": (
        "{% block body %}One{% endblock %}\n{% block body %}Two{% endblock %}",
        "{% block body %}One{% endblock %}\n{% block footer %}Two{% endblock %}",
    ),
    "T044": ("{{ if user }}", "{% if user %}Hello{% endif %}"),
    "T045": ("<!-- {% include \"menu.html\" %} -->", "{# {% include \"menu.html\" %} #}"),
    "D004": (
        '<link rel="stylesheet" href="/static/shop.css">',
        '<link rel="stylesheet" href="{% static \'shop.css\' %}">',
    ),
    "D018": ('<a href="/cart">Cart</a>', '<a href="{% url \'cart\' %}">Cart</a>'),
    "D058": ("{% include\n   \"menu.html\" %}", '{% include "menu.html" %}'),
    "D059": (
        "{# The menu #}\n{# of the shop #}",
        "{% comment %}\n    The menu\n    of the shop\n{% endcomment %}",
    ),
    "J004": (
        '<link rel="stylesheet" href="/static/shop.css">',
        '<link rel="stylesheet" href="{{ url_for(\'static\', filename=\'shop.css\') }}">',
    ),
    "J018": ('<a href="/cart">Cart</a>', '<a href="{{ url_for(\'cart\') }}">Cart</a>'),
}
OTHER_PROFILE = {"T028": "jinja", "H041": "django"}


def reports(code: str, template: str) -> bool:
    profile = OTHER_PROFILE.get(code, PROFILES[code[0]])
    done = subprocess.run(
        [BINARY, "-", "--profile", profile, "--include", code, "--no-github-output",
         "--linter-output-format", "{code}"],
        input=template + "\n", capture_output=True, encoding="utf-8", cwd=DOCS, check=False,
    )
    if done.returncode not in (0, 1):
        sys.exit(f"{code}: {done.stderr or done.stdout}")
    return code in done.stdout.split()


def check(code: str) -> list[str]:
    bad, good = EXAMPLES[code]
    return [f"{code}: the first example is not reported"] * (not reports(code, bad)) + [
        f"{code}: the second example is reported"
    ] * reports(code, good)


def fence(template: str) -> str:
    return f"```html+django\n{template}\n```\n"


def message(rule: dict) -> str:
    return rule["message"].replace("<", "&lt;").replace("*", "\\*")


def rules_page(rules: list[dict]) -> str:
    out = [
        HEAD,
        "# Rules\n",
        f"djlint-rs has the {len(rules)} rules of djLint, under the same codes. The first letter "
        "says what a rule is about and which [profiles](configuration.md#profiles) run it.\n",
        "Turn one off with `--ignore H021`, and one that is off by default on with "
        "`--include H017`. Both take several codes with commas between them, and have a "
        "[setting](configuration.md) of the same name.\n",
        "*Why?* leads to what djLint's documentation says of the rule.\n",
    ]
    for letter, name, note in FAMILIES:
        out += [f"## {name}\n", note + "\n"]
        for rule in sorted((r for r in rules if r["name"][0] == letter), key=lambda r: r["name"]):
            code = rule["name"]
            bad, good = EXAMPLES[code]
            link = f"https://djlint.com/docs/linter/#{code.lower()}"
            text = message(rule)
            out.append(f"### {code}\n")
            out.append(f"{text} [Why?]({link})\n")
            notes = [] if rule["default"] else [f"Off by default: turn it on with `--include {code}`."]
            if rule["exclude"]:
                skipped = ", ".join(f"`{p}`" for p in sorted(rule["exclude"]))
                notes.append(f"Not for {skipped}.")
            if notes:
                out.append(" ".join(notes) + "\n")
            out += ["Reported:\n", fence(bad), "Not reported:\n", fence(good)]
    return "\n".join(out)


def options_page() -> str:
    text = subprocess.run(
        [BINARY, "--help"], capture_output=True, encoding="utf-8", check=True,
        env={**os.environ, "COLUMNS": "80"},
    ).stdout.replace("\r\n", "\n")
    return "\n".join([
        HEAD,
        "# Options\n",
        "What `djlint-rs --help` prints. The options are djLint's, and so are the names they "
        "have in a [settings file](configuration.md): `--max-line-length` is `max_line_length`.\n",
        f"```text\n{text.rstrip()}\n```\n",
    ])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="fail if a page is out of date")
    args = parser.parse_args()

    rules = json.loads((ROOT / "data/djlint_patterns.json").read_text(encoding="utf-8"))["rules"]
    codes = {rule["name"] for rule in rules}
    problems = [f"{code}: no example" for code in sorted(codes - EXAMPLES.keys())]
    problems += [f"{code}: no such rule" for code in sorted(EXAMPLES.keys() - codes)]
    with ThreadPoolExecutor() as pool:
        problems += [p for found in pool.map(check, sorted(codes & EXAMPLES.keys())) for p in found]
    if problems:
        sys.exit("\n".join(problems))

    for name, page in {"rules.md": rules_page(rules), "options.md": options_page()}.items():
        path = DOCS / name
        if args.check:
            if not path.exists() or path.read_text(encoding="utf-8") != page:
                sys.exit(f"docs/{name} is out of date: run python tools/make_docs.py")
        else:
            path.write_text(page, encoding="utf-8", newline="\n")
    print(f"{len(rules)} rules, {2 * len(rules)} examples checked")


if __name__ == "__main__":
    main()
