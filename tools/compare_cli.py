"""Run djLint and djlint-rs over a matrix of command lines and settings files.

    .venv-ref/Scripts/python -I tools/compare_cli.py [-k NAME] [--show]

Each case builds a small project in a temporary folder (templates, a
pyproject.toml, djlint.toml, .djlintrc, .editorconfig, rules files...), runs
both tools there with the same arguments, stdin and environment, and
compares stdout, stderr, the exit code and the files of the project
afterwards, byte for byte. The program name djlint-rs is read as djlint. A
case marked `expect` differs on purpose (the TOML parser words its errors
differently, for one); it is listed apart with the reason, and fails the run if it unexpectedly agrees,
so the list stays true.

`--djlint-repo PATH` also runs, from the root of a djLint checkout, the
command lines of djLint's own configuration tests (tests/test_config), both
linting and with --check.

`-k` runs the cases whose name contains the text; `--show` prints both
outputs of each case that differs. It exits with 1 when an unexpected
difference is found. DJLINT_REF and DJLINT_RS override the binaries.
"""

from __future__ import annotations

import argparse
import os
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field, replace
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
if sys.platform == "win32":
    DJLINT = Path(os.environ.get("DJLINT_REF", ROOT / ".venv-ref" / "Scripts" / "djlint.exe"))
    RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / "djlint-rs.exe"))
else:
    DJLINT = Path(os.environ.get("DJLINT_REF", ROOT / ".venv-ref" / "bin" / "djlint"))
    RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / "djlint-rs"))

# Templates with findings of several kinds.
PAGE = """<!DOCTYPE html>
<html>
<head><title>t</title></head>
<body>
<IMG src="a.png">
<div class="a"  id="b"><p>text</div>
{% if x %}<a href="#">link</a>{%endif%}
<br/>
</body>
</html>
"""
CLEAN = """<!DOCTYPE html>
<html lang="en">
    <head>
        <title>t</title>
    </head>
    <body>
        <p>ok</p>
    </body>
</html>
"""
BLOCKS = """{% toc %}
<div>{% card %}<p>x</p>{% endcard %}</div>
{% endtoc %}
<mjml><p>{% raw %}<IMG>{% endraw %}</p></mjml>
{% blocktrans %}<img src="x">{% endblocktrans %}
"""
# T038 reads custom_blocks: an unclosed {% section %} only counts as one.
UNCLOSED = """{% toc %}
<div>{% if x %}<p>{% endtoc %}</p>{% endif %}</div>
{% card %}<span>x</span>
{% endcard %}
{% toc %}{% section %}{% endtoc %}
<img src="{% if a %}{% toc %}x{% endtoc %}{% endif %}" alt="b">
"""
PRAGMA = "{# djlint:on #}\n" + PAGE
HTML_PRAGMA = "<!-- djlint:on -->\n" + PAGE
RULES = """- rule:
    name: T901
    message: No foo here
    flags: re.I
    patterns:
    - foo
- rule:
    name: T902
    message: Bundled rule reused
    python_module: djlint.rules.H025
- rule:
    name: T903
    patterns:
    - bar
"""
# Formatting changes lines in several places of it, some of them far apart.
LONG = (
    "<div><p>first</p></div>\n"
    + "".join(f"<div>\n    <p>{i}</p>\n</div>\n" for i in range(80))
    + "<div><p>last</p></div>\n"
)
SCRIPTS = """<style>
a{color:red}
{% if x %}
b{color:blue}
{% endif %}
</style>
<div>
    <script>
let a={b:1};
{% include "x.js" %}
    </script>
    <script type="text/template"><b>{{ x }}</b></script>
</div>
"""
MAKO = """## a comment
<div>
% if x > 1:
<p>${x | h}</p>
% endif
</div>
<%def name="f()">
<b>1</b>
</%def>
"""
# str.splitlines() breaks lines at characters that end none in a file.
SEPARATORS = "<p>a\u2028b\x0cc\x85d</p>\n<div><p>\x1b[31mred</p></div>\n"


@dataclass
class Case:
    name: str
    args: list[str]
    files: dict[str, str | bytes] = field(default_factory=dict)
    stdin: bytes | None = None
    env: dict[str, str] = field(default_factory=dict)
    cwd: str = "."
    expect: str = ""
    # Run in this folder as it is, rather than in a temporary project.
    root: Path | None = None
    # djLint crashes here: compare stdout, the exit code and the last two
    # lines of stderr (the exception and djLint's apology), not the
    # traceback above them, which names djLint's own source lines.
    crash: bool = False
    # Files of the project that cannot be written to.
    readonly: tuple[str, ...] = ()
    # Press Ctrl+C once it waits for stdin.
    interrupt: bool = False


def project(**extra: str | bytes) -> dict[str, str | bytes]:
    files: dict[str, str | bytes] = {"templates/page.html": PAGE, "templates/clean.html": CLEAN}
    files.update({k.replace("__", "/").replace("_DOT_", "."): v for k, v in extra.items()})
    return files


def cases() -> list[Case]:
    out = [
        # the command line
        Case("help", ["--help"]),
        Case("help-short", ["-h"]),
        Case("version", ["--version"], expect="djlint-rs prints its own version"),
        Case("no-args", []),
        Case("missing-path", ["nofile.html"]),
        Case("unknown-option", [".", "--profil", "django"]),
        Case("unknown-option-many", [".", "--s"]),
        Case("unknown-short", [".", "-x"]),
        Case("bad-int", [".", "--indent", "x"]),
        Case("bad-choice", [".", "--quote-style", "x"]),
        Case("missing-value", [".", "--profile"]),
        Case("two-values", [".", "--per-file-ignores", "a"]),
        Case("flag-with-value", [".", "--lint=1"]),
        Case("config-missing", [".", "--configuration", "nope.toml"]),
        Case("config-dir", [".", "--configuration", "."]),
        Case("rules-missing", [".", "--rules", "nope.yaml"]),
        Case("bad-profile", [".", "--profile", "bad"]),
        Case("eager-help-wins", ["--indent", "x", "--help"]),
        Case("double-dash", ["--", "templates"], project()),
        Case("equals-value", ["templates", "--profile=django"], project()),
        Case("short-joined", ["templates", "-iH006,H013"], project()),
        Case("lsp", ["--lsp"]),
        Case("lsp-with-files", ["templates", "--lsp"], project()),
        # linting and output
        Case("lint", ["templates"], project()),
        Case("lint-file", ["templates/page.html"], project()),
        Case("lint-django", ["templates", "--profile", "django"], project()),
        Case("lint-handlebars", ["templates", "--profile", "handlebars"], project()),
        Case("quiet", ["templates", "--quiet"], project()),
        Case("warn", ["templates", "--warn"], project()),
        Case("statistics", ["templates", "--statistics"], project()),
        Case("format-filename", ["templates", "--linter-output-format", "{filename}:{line}: {code} {message}"], project()),
        Case("format-spec", ["templates", "--linter-output-format", "{code:>6}|{line:<8}|{match!r}"], project()),
        Case("format-end", ["templates", "--linter-output-format", "{code} {line}-{end}"], project()),
        Case("format-unknown", ["templates", "--linter-output-format", "{foo} {code}"], project()),
        Case("format-broken", ["templates", "--linter-output-format", "{code"], project()),
        Case("format-bad-conversion", ["templates", "--linter-output-format", "{code!x}"], project(), crash=True),
        Case("format-attribute", ["templates", "--linter-output-format", "{code.x}"], project(), crash=True),
        Case("format-index", ["templates", "--linter-output-format", "{code[99]} {code[2]}"], project(), crash=True),
        Case("format-nested-spec", ["templates", "--linter-output-format", "{code:{line}}"], project(), crash=True),
        Case("format-bad-spec", ["templates", "--linter-output-format", "{code:d}"], project(), crash=True),
        Case("format-zero-fill", ["templates", "--linter-output-format", "{code:06}|{code:>06}|{line[0]!a}"], project()),
        Case("format-empty", ["templates", "--linter-output-format", ""], project()),
        Case("github", ["templates", "--github-output"], project()),
        Case("github-env", ["templates"], project(), env={"GITHUB_ACTIONS": "true"}),
        Case("github-env-off", ["templates", "--no-github-output"], project(), env={"GITHUB_ACTIONS": "true"}),
        Case("github-statistics", ["templates", "--github-output", "--statistics"], project()),
        Case("sarif", ["templates", "--sarif"], project()),
        Case("sarif-clean", ["templates/clean.html", "--sarif"], project()),
        Case("sarif-django", ["templates", "--sarif", "--profile", "django"], project()),
        Case("ignore-include", ["templates", "--ignore", "H006,h013", "--include", "H017,H006"], project()),
        Case("include-never-runs", ["templates", "--profile", "django", "--include", "J004"], project()),
        Case("h017-h018", ["templates", "--include", "H017"], project()),
        Case("per-file-ignores", ["templates", "--per-file-ignores", "page", "H006,H013", "--per-file-ignores", "clean", "H999"], project()),
        Case("per-file-bad-regex", ["templates", "--per-file-ignores", "*.html", "H006"], project()),
        Case("exclude-glob", ["templates", "--exclude", "*.min.html"], project()),
        Case("exclude-all", ["templates", "--exclude", "page,clean"], project()),
        Case("extend-exclude", ["templates", "--extend-exclude", "clean"], project()),
        Case("no-files", ["templates", "--extension", "xyz"], project()),
        Case("no-files-allowed", ["templates", "--extension", "xyz", "--allow-empty-input"], project()),
        Case("extension-dot", ["templates", "-e", ".html"], project()),
        Case("extension-glob", ["templates", "-e", "htm*"], project(templates__a_DOT_htm=PAGE)),
        Case("extension-class", ["templates", "-e", "[!x]tm?"], project(templates___DOT_html=PAGE, templates__a_DOT_xtml=PAGE)),
        Case("invalid-utf8", ["templates"], project(templates__bad_DOT_html=b"<p>\xff\xfe</p>\n")),
        Case("utf8-bom", ["templates"], project(templates__bom_DOT_html="\ufeff<IMG src=x>\n")),
        Case("crlf-file", ["templates"], project(templates__crlf_DOT_html="<p>\r\n\r\n\r\n\r\n</p>\r\n")),
        Case("max-blank-lines", ["templates", "--max-blank-lines", "2", "--preserve-blank-lines"], project()),
        Case("js-css-warnings", ["templates", "--indent-js", "2", "--indent-css", "2", "--format-attribute-js-json-min-props", "3"], project()),
        Case("layout-flags", ["templates", "--indent", "2", "--max-line-length", "80", "--max-attribute-length", "10", "--single-attribute-per-line", "--line-break-after-multiline-tag", "--no-indent-inner-html", "--keep-br-inline", "--blank-line-after-tag", "load", "--blank-line-before-tag", "block", "--preserve-leading-space", "--no-line-after-yaml", "--sort-attributes", "--sort-load-tags", "--name-endblocks", "--no-entity-formatting", "--no-function-formatting", "--no-set-formatting", "--preserve-class-newlines", "--format-attribute-template-tags", "--format-css", "--format-js", "--format-attribute-js-json", "--format-attribute-js-json-pattern", "^on"], project()),
        Case("close-void-ignore-case", ["templates", "--close-void-tags", "--ignore-case"], project()),
        Case("custom-blocks", ["templates", "--profile", "django", "--custom-blocks", "toc,card", "--custom-html", "mjml"], project(templates__blocks_DOT_html=BLOCKS)),
        Case("custom-blocks-t038", ["templates", "--profile", "django", "--custom-blocks", "toc,card,section"], project(templates__unclosed_DOT_html=UNCLOSED)),
        Case("custom-blocks-t038-setting", ["templates"], project(templates__unclosed_DOT_html=UNCLOSED, pyproject_DOT_toml='[tool.djlint]\nprofile = "django"\ncustom_blocks = "toc, card,section,"\n')),
        Case("ignore-blocks", ["templates", "--profile", "django", "--ignore-blocks", "raw,blocktrans"], project(templates__blocks_DOT_html=BLOCKS)),
        Case("require-pragma", ["templates", "--require-pragma"], project(templates__pragma_DOT_html=PRAGMA, templates__htmlpragma_DOT_html=HTML_PRAGMA)),
        Case("require-pragma-html", ["templates", "--require-pragma", "--profile", "html"], project(templates__pragma_DOT_html=PRAGMA, templates__htmlpragma_DOT_html=HTML_PRAGMA)),
        Case("require-pragma-none", ["templates/page.html", "--require-pragma"], project()),
        Case("use-gitignore", ["templates", "--use-gitignore"], project(_DOT_gitignore="clean.html\n", _DOT_git__HEAD="ref: x\n")),
        Case("use-gitignore-negated", ["templates", "--use-gitignore"], project(_DOT_gitignore="*\n!*/\n!page.html\n")),
        Case("use-gitignore-one-level", ["templates", "--use-gitignore"], project(_DOT_gitignore="templates/*\n", templates__sub__page_DOT_html=PAGE)),
        Case("use-gitignore-braces", ["templates", "--use-gitignore"], project(_DOT_gitignore="{clean,page}.html\n[!c]*.html\n")),
        Case("use-gitignore-invalid", ["templates", "--use-gitignore"], project(_DOT_gitignore="clean.html\n!\n")),
        # stdin
        Case("stdin", ["-"], stdin=PAGE.encode()),
        Case("stdin-crlf", ["-"], stdin=PAGE.replace("\n", "\r\n").encode()),
        Case("stdin-filename", ["-", "--stdin-filename", "templates/page.html"], project(), stdin=PAGE.encode()),
        Case("stdin-filename-format", ["-", "--stdin-filename", "x/page.html", "--linter-output-format", "{filename} {code}"], stdin=PAGE.encode()),
        Case("stdin-filename-blank", ["-", "--stdin-filename", ""], project(djlint_DOT_toml='ignore = "H006"\n'), stdin=PAGE.encode()),
        Case("stdin-excluded", ["-", "--stdin-filename", "node_modules/a.html"], stdin=PAGE.encode()),
        Case("stdin-per-file", ["-", "--stdin-filename", "a/page.html", "--per-file-ignores", "a/", "H006"], stdin=PAGE.encode()),
        Case("stdin-pragma-missing", ["-", "--require-pragma"], stdin=PAGE.encode()),
        Case("stdin-pragma", ["-", "--require-pragma"], stdin=PRAGMA.encode()),
        Case("stdin-github", ["-", "--github-output"], stdin=PAGE.encode()),
        Case("stdin-sarif", ["-", "--sarif"], stdin=PAGE.encode()),
        Case("stdin-statistics", ["-", "--statistics"], stdin=PAGE.encode()),
        Case("stdin-bad-utf8", ["-"], stdin=b"<p>\xff</p>"),
        Case("stdin-files-setting", ["-"], project(pyproject_DOT_toml='[tool.djlint]\nfiles = ["templates/page.html"]\n'), stdin=CLEAN.encode()),
        Case("stdin-files-setting-named", ["-", "--stdin-filename", "x.html"], project(pyproject_DOT_toml='[tool.djlint]\nfiles = ["templates/page.html"]\n'), stdin=CLEAN.encode()),
        # formatting
        Case("reformat", ["templates", "--reformat"], project()),
        Case("reformat-file", ["templates/page.html", "--reformat"], project()),
        Case("reformat-clean", ["templates/clean.html", "--reformat"], project()),
        Case("reformat-lint", ["templates", "--reformat", "--lint"], project()),
        Case("reformat-quiet", ["templates", "--reformat", "--quiet"], project()),
        Case("reformat-warn", ["templates", "--reformat", "--warn"], project()),
        Case("reformat-check", ["templates", "--reformat", "--check"], project()),
        Case("reformat-github", ["templates", "--reformat", "--github-output"], project()),
        Case("reformat-sarif", ["templates", "--reformat", "--sarif"], project()),
        Case("reformat-statistics", ["templates", "--reformat", "--lint", "--statistics"], project()),
        Case("reformat-long", ["templates", "--reformat"], project(templates__long_DOT_html=LONG)),
        Case("reformat-crlf", ["templates", "--reformat", "--lint"], project(templates__page_DOT_html=PAGE.replace("\n", "\r\n"))),
        Case("reformat-crlf-clean", ["templates", "--reformat"], project(templates__clean_DOT_html=CLEAN.replace("\n", "\r\n"))),
        Case("reformat-mixed-newlines", ["templates", "--reformat"], project(templates__clean_DOT_html=CLEAN.replace("\n", "\r\n", 3))),
        Case("reformat-lone-cr", ["templates", "--reformat"], project(templates__clean_DOT_html=CLEAN.replace("\n", "\r"))),
        Case("reformat-no-final-newline", ["templates", "--reformat"], project(templates__clean_DOT_html=CLEAN.rstrip("\n"))),
        Case("reformat-empty", ["templates", "--reformat", "--lint"], project(templates__empty_DOT_html="", templates__blank_DOT_html="\n\n")),
        Case("reformat-bom", ["templates", "--reformat"], project(templates__bom_DOT_html="\ufeff" + PAGE)),
        Case("reformat-separators", ["templates", "--reformat"], project(templates__sep_DOT_html=SEPARATORS)),
        Case("reformat-invalid-utf8", ["templates", "--reformat"], project(templates__bad_DOT_html=b"<p>\xff\xfe</p>\n")),
        Case("reformat-invalid-utf8-sarif", ["templates", "--check", "--sarif"], project(templates__bad_DOT_html=b"<p>\xff\xfe</p>\n")),
        Case("reformat-readonly", ["templates", "--reformat", "--lint"], project(), readonly=("templates/page.html",)),
        Case("reformat-readonly-github", ["templates", "--reformat", "--github-output"], project(), readonly=("templates/page.html",)),
        Case("reformat-pragma", ["templates", "--reformat", "--require-pragma"], project(templates__pragma_DOT_html=PRAGMA)),
        Case("reformat-no-files", ["templates", "--reformat", "--extension", "xyz"], project()),
        Case("reformat-indent", ["templates", "--reformat", "--indent", "2"], project()),
        Case("reformat-css-js", ["templates", "--reformat", "--format-css", "--format-js", "--profile", "django"], project(templates__scripts_DOT_html=SCRIPTS)),
        Case("reformat-css-js-settings", ["templates", "--reformat"], project(templates__scripts_DOT_html=SCRIPTS, pyproject_DOT_toml='[tool.djlint]\nformat_css = true\nformat_js = true\n[tool.djlint.js]\nindent_size = 2\n[tool.djlint.css]\nindent_size = 8\n')),
        Case("reformat-bad-js-settings", ["templates", "--reformat"], project(templates__page_DOT_html=SCRIPTS, pyproject_DOT_toml='[tool.djlint]\nformat_js = true\n[tool.djlint.js]\nbrace_style = "nope"\n'), crash=True),
        Case("reformat-mako", ["templates", "--reformat", "--profile", "mako"], project(templates__mako_DOT_html=MAKO)),
        Case("reformat-editorconfig", ["templates", "--reformat"], project(_DOT_editorconfig="root = true\n[*.html]\nindent_size = 2\n", templates__sub__page_DOT_html=PAGE, templates__sub___DOT_editorconfig="[page.html]\nindent_size = 8\nmax_line_length = 10\n")),
        Case("check", ["templates", "--check"], project()),
        Case("check-clean", ["templates/clean.html", "--check"], project()),
        Case("check-lint", ["templates", "--check", "--lint"], project()),
        Case("check-lint-filename", ["templates", "--check", "--lint", "--linter-output-format", "{filename}:{line} {code}"], project()),
        Case("check-lint-bad-format", ["templates", "--check", "--lint", "--linter-output-format", "{code!x}"], project(), crash=True),
        Case("check-quiet", ["templates", "--check", "--quiet"], project()),
        Case("check-lint-quiet", ["templates", "--check", "--lint", "--quiet"], project()),
        Case("check-warn", ["templates", "--check", "--warn"], project()),
        Case("check-long", ["templates", "--check"], project(templates__long_DOT_html=LONG)),
        Case("check-crlf", ["templates", "--check", "--lint"], project(templates__page_DOT_html=PAGE.replace("\n", "\r\n"))),
        Case("check-newlines-only", ["templates", "--check"], project(templates__page_DOT_html=CLEAN.replace("\n", "\r\n", 3), templates__clean_DOT_html=CLEAN.rstrip("\n"))),
        Case("check-separators", ["templates", "--check"], project(templates__sep_DOT_html=SEPARATORS)),
        Case("check-github", ["templates", "--check", "--github-output"], project()),
        Case("check-lint-github", ["templates", "--check", "--lint", "--github-output", "--statistics"], project()),
        Case("check-sarif", ["templates", "--check", "--sarif"], project()),
        Case("check-lint-sarif", ["templates", "--check", "--lint", "--sarif"], project()),
        Case("check-statistics", ["templates", "--check", "--statistics"], project()),
        Case("check-setting", ["templates"], project(pyproject_DOT_toml="[tool.djlint]\ncheck = true\n")),
        Case("reformat-setting", ["templates"], project(pyproject_DOT_toml="[tool.djlint]\nreformat = true\n")),
        # formatting stdin
        Case("stdin-reformat", ["-", "--reformat"], stdin=PAGE.encode()),
        Case("stdin-reformat-clean", ["-", "--reformat"], stdin=CLEAN.encode()),
        Case("stdin-reformat-crlf", ["-", "--reformat", "--lint"], stdin=PAGE.replace("\n", "\r\n").encode()),
        Case("stdin-reformat-empty", ["-", "--reformat"], stdin=b""),
        Case("stdin-reformat-ansi", ["-", "--reformat"], stdin=SEPARATORS.encode()),
        Case("stdin-reformat-lint", ["-", "--reformat", "--lint"], stdin=PAGE.encode()),
        Case("stdin-reformat-lint-quiet", ["-", "--reformat", "--lint", "--quiet"], stdin=PAGE.encode()),
        Case("stdin-reformat-lint-github", ["-", "--reformat", "--lint", "--github-output", "--statistics"], stdin=PAGE.encode()),
        Case("stdin-reformat-lint-sarif", ["-", "--reformat", "--lint", "--sarif"], stdin=PAGE.encode()),
        Case("stdin-reformat-sarif", ["-", "--reformat", "--sarif"], stdin=PAGE.encode()),
        Case("stdin-reformat-statistics", ["-", "--reformat", "--lint", "--statistics"], stdin=PAGE.encode()),
        Case("stdin-reformat-bad-utf8", ["-", "--reformat"], stdin=b"<p>\xff</p>"),
        Case("stdin-reformat-pragma-missing", ["-", "--reformat", "--require-pragma"], stdin=PAGE.replace("\n", "\r\n").encode()),
        Case("stdin-reformat-pragma", ["-", "--reformat", "--require-pragma"], stdin=PRAGMA.encode()),
        Case("stdin-reformat-excluded", ["-", "--reformat", "--stdin-filename", "node_modules/a.html"], stdin=PAGE.encode()),
        Case("stdin-reformat-filename", ["-", "--reformat", "--lint", "--stdin-filename", "./a//page.html", "--per-file-ignores", "^a/page", "H006"], stdin=PAGE.encode()),
        Case("stdin-reformat-empty-filename", ["-", "--reformat", "--lint", "--stdin-filename", "", "--linter-output-format", "{filename} {code}"], stdin=PAGE.encode()),
        Case("stdin-reformat-editorconfig", ["-", "--reformat", "--stdin-filename", "sub/page.html"], project(sub___DOT_editorconfig="[*.html]\nindent_size = 1\n"), stdin=PAGE.encode()),
        Case("stdin-reformat-files-setting", ["-", "--reformat"], project(pyproject_DOT_toml='[tool.djlint]\nfiles = ["templates/page.html"]\n'), stdin=CLEAN.encode()),
        Case("stdin-check", ["-", "--check"], stdin=PAGE.encode()),
        Case("stdin-check-clean", ["-", "--check"], stdin=CLEAN.encode()),
        Case("stdin-check-lint", ["-", "--check", "--lint"], stdin=PAGE.encode()),
        Case("stdin-check-warn", ["-", "--check", "--warn"], stdin=PAGE.encode()),
        Case("stdin-check-github", ["-", "--check", "--github-output"], stdin=PAGE.encode()),
        Case("stdin-check-sarif", ["-", "--check", "--lint", "--sarif"], stdin=PAGE.encode()),
        Case("stdin-check-excluded", ["-", "--check", "--stdin-filename", "node_modules/a.html"], stdin=PAGE.encode()),
        # settings files
        Case("pyproject", ["templates"], project(pyproject_DOT_toml='[tool.djlint]\nprofile = "django"\nignore = "H006"\nlinter_output_format = "{code}:{line}"\n')),
        Case("pyproject-lists", ["templates"], project(pyproject_DOT_toml='[tool.djlint]\nignore = ["H006", " H013 "]\ncustom_blocks = ["toc", "card"]\n')),
        Case("pyproject-empty", ["templates"], project(pyproject_DOT_toml="[tool.other]\nx = 1\n")),
        Case("djlint-toml", ["templates"], project(djlint_DOT_toml='profile = "jinja"\nquiet = true\n')),
        Case("dot-djlint-toml", ["templates"], project(_DOT_djlint_DOT_toml='ignore = "H013"\n')),
        Case("djlintrc", ["templates"], project(_DOT_djlintrc='{"profile": "nunjucks", "include": "H017"}')),
        Case("pyproject-wins", ["templates"], project(pyproject_DOT_toml='[tool.djlint]\nquiet = true\n', djlint_DOT_toml='quiet = false\n', _DOT_djlintrc="{}")),
        Case("djlint-toml-wins", ["templates"], project(djlint_DOT_toml='quiet = true\n', _DOT_djlint_DOT_toml="", _DOT_djlintrc="{}")),
        Case("unknown-setting", ["templates"], project(_DOT_djlintrc='{"ignor": "H006", "zzz": 1}')),
        Case("string-bool", ["templates"], project(_DOT_djlintrc='{"quiet": "True", "use_gitignore": " false"}')),
        Case("bad-bool", ["templates"], project(_DOT_djlintrc='{"quiet": "yes"}')),
        Case("null-bool", ["templates"], project(_DOT_djlintrc='{"quiet": null}')),
        Case("string-int", ["templates"], project(_DOT_djlintrc='{"max_blank_lines": "3"}')),
        Case("float-int", ["templates"], project(_DOT_djlintrc='{"indent": 2.0, "max_line_length": 2.5}')),
        Case("bad-int-setting", ["templates"], project(_DOT_djlintrc='{"indent": "two"}')),
        Case("bad-quote-setting", ["templates"], project(_DOT_djlintrc='{"quote_style": "back"}')),
        Case("bad-profile-setting", ["templates"], project(_DOT_djlintrc='{"profile": 5}')),
        Case("bad-format-setting", ["templates"], project(_DOT_djlintrc='{"linter_output_format": "{nope}"}')),
        Case("number-format-setting", ["templates"], project(_DOT_djlintrc='{"linter_output_format": 5}'), expect="djLint crashes; djlint-rs says what the setting should be"),
        Case("text-js-setting", ["templates"], project(_DOT_djlintrc='{"js": "x"}'), expect="djLint crashes; djlint-rs says what the setting should be"),
        Case("empty-format-setting", ["templates"], project(_DOT_djlintrc='{"linter_output_format": ""}')),
        Case("exclude-setting", ["templates"], project(_DOT_djlintrc='{"exclude": ["clean", "x,y"]}')),
        Case("exclude-empty-setting", ["templates"], project(_DOT_djlintrc='{"exclude": ""}')),
        Case("per-file-setting", ["templates"], project(_DOT_djlintrc='{"per-file-ignores": {"page": ["H006", "H013"], "x": "H999"}}')),
        Case("js-setting", ["templates"], project(_DOT_djlintrc='{"js": {"indent_size": 2}, "css": {}, "format_attribute_js_json_pattern": "x"}')),
        Case("djlintrc-malformed", ["templates"], project(_DOT_djlintrc='{"profile": "django",}')),
        Case("djlintrc-not-table", ["templates"], project(_DOT_djlintrc="[1, 2]")),
        Case("djlintrc-bad-utf8", ["templates"], project(_DOT_djlintrc=b'{"x": "\xff"}')),
        Case("toml-malformed", ["templates"], project(djlint_DOT_toml="profile = \n"), expect="the toml crate words TOML errors unlike tomllib"),
        Case("pyproject-tool-not-table", ["templates"], project(pyproject_DOT_toml='tool = "x"\n')),
        Case("pyproject-djlint-not-table", ["templates"], project(pyproject_DOT_toml='[tool]\ndjlint = 3\n')),
        Case("configuration", ["templates", "--configuration", "global.toml"], project(global_DOT_toml='profile = "django"\nignore = "H006"\n')),
        Case("configuration-merge", ["templates", "--configuration", "global.toml"], project(global_DOT_toml='profile = "django"\nignore = "H006"\n', djlint_DOT_toml='ignore = "H013"\n')),
        Case("prefer-configuration", ["templates", "--configuration", "global.toml", "--prefer-configuration"], project(global_DOT_toml='profile = "django"\nignore = "H006"\n', djlint_DOT_toml='ignore = "H013"\n')),
        Case("prefer-without-configuration", ["templates", "--prefer-configuration"], project()),
        Case("configuration-pyproject", ["templates", "--configuration", "other/pyproject.toml"], project(other__pyproject_DOT_toml='[tool.djlint]\nignore = "H006"\n')),
        Case("configuration-djlintrc", ["templates", "--configuration", "cfg.json"], project(cfg_DOT_json='{"ignore": "H006"}')),
        Case("configuration-malformed", ["templates", "--configuration", "cfg.json"], project(cfg_DOT_json='{')),
        Case("require-pragma-setting", ["templates"], project(pyproject_DOT_toml="[tool.djlint]\nrequire_pragma = true\n", templates__pragma_DOT_html=PRAGMA)),
        Case("files-setting", ["-"], project(pyproject_DOT_toml='[tool.djlint]\nfiles = ["templates/page.html", "templates/clean.html"]\n')),
        Case("editorconfig", ["templates"], project(_DOT_editorconfig="root = true\n[*.html]\nindent_size = 2\nmax_line_length = 100\n")),
        Case("editorconfig-from-root", ["templates", "--check"], project(_DOT_editorconfig="[/templates/*.html]\nindent_size = 2\n")),
        Case("project-root-from-subfolder", ["page.html"], project(djlint_DOT_toml='ignore = "H006"\n'), cwd="templates"),
        # custom rules
        Case("rules-file", ["templates", "--rules", "rules.yaml"], project(rules_DOT_yaml=RULES, templates__foo_DOT_html="<p>FOO bar</p>\n")),
        Case("rules-project", ["templates"], project(_DOT_djlint_rules_DOT_yaml=RULES, templates__foo_DOT_html="<p>FOO bar</p>\n")),
        Case("rules-ignore", ["templates", "--ignore", "T901,T902"], project(_DOT_djlint_rules_DOT_yaml=RULES, templates__foo_DOT_html="<p>FOO</p>\n")),
        Case("rules-empty", ["templates"], project(_DOT_djlint_rules_DOT_yaml="")),
        Case("rules-not-list", ["templates"], project(_DOT_djlint_rules_DOT_yaml="rule: 1\n")),
        Case("rules-bad-yaml", ["templates"], project(_DOT_djlint_rules_DOT_yaml="- rule: [\n"), expect="yaml-rust2 words YAML errors unlike PyYAML"),
        Case("rules-exclude-profile", ["templates", "--profile", "django"], project(_DOT_djlint_rules_DOT_yaml="- rule:\n    name: T904\n    message: m\n    exclude: [django]\n    patterns: [p]\n", templates__foo_DOT_html="<p>x</p>\n")),
        Case("rules-python-module", ["templates"], project(_DOT_djlint_rules_DOT_yaml="- rule:\n    name: T905\n    message: m\n    python_module: myrules.T905\n"), expect="djLint imports the module (and stops when it is missing); djlint-rs skips the rule with a warning"),
    ]
    if sys.platform != "win32":  # which has no SIGINT to send
        out.append(Case("ctrl-c", ["-"], interrupt=True))
    return out


def djlint_test_cases(repo: Path) -> list[Case]:
    """The command lines of djLint's configuration tests, with --lint."""
    base = "tests/test_config"
    folders = sorted(
        p.name for p in (repo / base).iterdir() if p.is_dir() and not p.name.startswith("__")
    )
    out = [Case(f"djlint:{name}", [f"{base}/{name}"], root=repo) for name in folders]
    runs = [
        ["test_excludes", "--profile", "django"],
        ["test_profile/html.html", "--profile", "jinja"],
        ["test_profile/html.html", "--profile", "handlebars"],
        ["test_gitignore/html_two.html", "--use-gitignore"],
        ["test_pragmas", "--require-pragma"],
        ["test_pragmas", "--require-pragma", "--profile", "django"],
        ["test_pragmas", "--require-pragma", "--profile", "golang"],
        ["test_pragmas", "--require-pragma", "--profile", "handlebars"],
        ["test_pragmas", "--require-pragma", "--profile", "html"],
        ["test_linter_output_format", "--statistics"],
        ["test_per_file_ignores", "--sarif"],
        ["test_per_file_ignores", "--github-output"],
    ]
    for args in runs:
        out.append(Case(f"djlint:{' '.join(args)}", [f"{base}/{args[0]}", *args[1:]], root=repo))
    for config in (".djlintrc_global", "djlint_toml_global.toml"):
        conf = f"{base}/test_files/{config}"
        out.append(Case(f"djlint:files {config}", ["-", "--configuration", conf], root=repo))
        out.append(
            Case(
                f"djlint:files stdin-filename {config}",
                ["-", "--stdin-filename", "editor.html", "--configuration", conf],
                stdin=b"<div><p>editor</p></div>",
                root=repo,
            )
        )
    conf = f"{base}/test_djlintrc_custom/djlint-cust.toml"
    out.append(Case("djlint:custom configuration", [f"{base}/test_djlintrc_custom", "--configuration", conf], root=repo))
    html = b"<img src=x>\n<div><p id=a></p></div>\n"
    conf = f"{base}/test_stdin_filename/pyproject.toml"
    for name in (None, "myfile.html", "other.html", "a\\b.html"):
        args = ["-", "--configuration", conf]
        if name:
            args += ["--stdin-filename", name]
        out.append(Case(f"djlint:stdin-filename {name}", args, stdin=html, root=repo))
    out.append(Case("djlint:stdin ignore", ["-", "--ignore", "H011, H013"], stdin=b"<img src=x>\n", root=repo))
    out.append(Case("djlint:stdin gitignore", ["-", "--use-gitignore"], stdin=b'<div><p id="a"></p></div>', root=repo))
    checks = [replace(case, name=f"{case.name} --check", args=[*case.args, "--check"]) for case in out]
    return out + checks


def environment(extra: dict[str, str]) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k not in {"GITHUB_ACTIONS", "NO_COLOR", "COLUMNS"}}
    env.update({"PYTHONUTF8": "1", "COLUMNS": "80"})
    env.update(extra)
    return env


def run_interrupted(binary: Path, case: Case, folder: Path) -> tuple[bytes, bytes, int]:
    with subprocess.Popen(
        [str(binary), *case.args],
        cwd=folder,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=environment(case.env),
    ) as proc:
        time.sleep(3)  # nothing tells when it starts to wait
        proc.send_signal(signal.SIGINT)
        try:
            proc.wait(30)
        except subprocess.TimeoutExpired:
            proc.kill()
        return proc.stdout.read(), proc.stderr.read(), proc.returncode


def run(binary: Path, case: Case, folder: Path) -> tuple[bytes, bytes, int]:
    if case.interrupt:
        return run_interrupted(binary, case, folder)
    proc = subprocess.run(
        [str(binary), *case.args],
        cwd=(case.root or folder) / case.cwd,
        input=case.stdin if case.stdin is not None else b"",
        capture_output=True,
        env=environment(case.env),
        timeout=120,
        check=False,
    )
    return proc.stdout, proc.stderr, proc.returncode


def write_project(case: Case, folder: Path) -> None:
    """Make the case's project afresh, whatever a run left in the folder."""
    for left in folder.iterdir():
        shutil.rmtree(left) if left.is_dir() else left.unlink()
    (folder / ".git").mkdir()  # the project root, whatever lies above
    for name, content in case.files.items():
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content if isinstance(content, bytes) else content.encode("utf-8"))
    for name in case.readonly:
        (folder / name).chmod(stat.S_IREAD)


def read_project(folder: Path) -> dict[str, bytes]:
    """The files of the project after a run, which can be written again."""
    files = {}
    for path in folder.rglob("*"):
        if path.is_file():
            path.chmod(stat.S_IREAD | stat.S_IWRITE)
            files[path.relative_to(folder).as_posix()] = path.read_bytes()
    return files


Outcome = tuple[bytes, bytes, int]


def normalize(outcome: Outcome) -> Outcome:
    """The outcome with one name for both tools.

    Both need it: the path of a checkout may hold the name too.
    """
    out, err, code = outcome
    return out.replace(b"djlint-rs", b"djlint"), err.replace(b"djlint-rs", b"djlint"), code


def compare(case: Case) -> tuple[Outcome, dict[str, bytes], Outcome, dict[str, bytes]]:
    """What each tool printed, and the project's files after it ran."""
    # The same folder for both, since its path is in the output.
    with tempfile.TemporaryDirectory(prefix="djlint-cli-") as tmp:
        folder = Path(tmp)
        write_project(case, folder)
        ref = run(DJLINT, case, folder)
        ref_files = read_project(folder)
        write_project(case, folder)
        got = run(RUST, case, folder)
        return ref, ref_files, got, read_project(folder)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("-k", help="only the cases whose name contains this")
    parser.add_argument("--show", action="store_true", help="print both outputs of a difference")
    parser.add_argument("--djlint-repo", type=Path, help="a djLint checkout, to run its config tests")
    options = parser.parse_args()
    all_cases = cases()
    if options.djlint_repo:
        all_cases += djlint_test_cases(options.djlint_repo.resolve())

    chosen = [case for case in all_cases if not options.k or options.k in case.name]
    with ThreadPoolExecutor(8) as pool:
        outcomes = list(pool.map(compare, chosen))

    same: list[str] = []
    expected: list[tuple[str, str]] = []
    failures: list[str] = []
    for case, (ref, ref_files, got, got_files) in zip(chosen, outcomes):
        ref, got = normalize(ref), normalize(got)
        if case.crash:
            ref = (ref[0], b"\n".join(ref[1].splitlines()[-2:]), ref[2])
            got = (got[0], b"\n".join(got[1].splitlines()[-2:]), got[2])
        agree = ref == got and ref_files == got_files
        if case.expect:
            if agree:
                failures.append(f"{case.name}: agrees, though listed as differing ({case.expect})")
            else:
                expected.append((case.name, case.expect))
            continue
        if agree:
            same.append(case.name)
            continue
        parts = [
            what
            for what, a, b in (("stdout", ref[0], got[0]), ("stderr", ref[1], got[1]), ("exit code", ref[2], got[2]))
            if a != b
        ]
        parts += [
            f"file {name}"
            for name in sorted(ref_files.keys() | got_files.keys())
            if ref_files.get(name) != got_files.get(name)
        ]
        failures.append(f"{case.name}: {', '.join(parts)} differ")
        if options.show:
            for label, (out, err, code) in (("djLint", ref), ("djlint-rs", got)):
                print(f"--- {case.name}: {label} (exit {code})")
                print("stdout:", out.decode("utf-8", "replace"))
                print("stderr:", err.decode("utf-8", "replace"))
            for name in ref_files:
                if ref_files[name] != got_files.get(name):
                    print(f"{name}: djLint wrote {ref_files[name]!r}")
                    print(f"{name}: djlint-rs wrote {got_files.get(name)!r}")

    print(f"{len(same)} cases agree byte for byte")
    for name, reason in expected:
        print(f"  expected difference: {name}: {reason}")
    for failure in failures:
        print(f"  DIFFERENT: {failure}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
