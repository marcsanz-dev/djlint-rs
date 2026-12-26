<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/marcsanz-dev/djlint-rs/main/assets/banner-dark.svg">
    <img alt="djlint-rs" src="https://raw.githubusercontent.com/marcsanz-dev/djlint-rs/main/assets/banner-light.svg" width="400">
  </picture>
</h1>

<p align="center">
  <b>djLint, 11 to 26 times faster, with the same output byte for byte.</b><br>
  A linter and formatter for HTML templates, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/marcsanz-dev/djlint-rs/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/marcsanz-dev/djlint-rs/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/marcsanz-dev/djlint-rs/actions/workflows/macos.yml"><img alt="macOS" src="https://github.com/marcsanz-dev/djlint-rs/actions/workflows/macos.yml/badge.svg"></a>
  <a href="https://pypi.org/project/djlint-rs/"><img alt="PyPI" src="https://img.shields.io/pypi/v/djlint-rs?color=e76624"></a>
  <a href="https://github.com/marcsanz-dev/djlint-rs/blob/main/LICENSE"><img alt="License: GPL v3+" src="https://img.shields.io/badge/license-GPLv3%2B-blue.svg"></a>
</p>

<p align="center">
  <a href="https://marcsanz-dev.github.io/djlint-rs/"><b>Documentation</b></a> ·
  <a href="#installation">Installation</a> ·
  <a href="#pre-commit">pre-commit</a> ·
  <a href="#editors">Editors</a> ·
  <a href="#usage">Usage</a> ·
  <a href="#what-differs">What differs</a> ·
  <a href="#how-parity-is-checked">How parity is checked</a>
</p>

<p align="center">
  <img alt="A template before and after djlint-rs --reformat, and two findings of the linter: T001, a variable without spaces, and H013, an image without an alt attribute" src="https://raw.githubusercontent.com/marcsanz-dev/djlint-rs/main/assets/demo.svg" width="880">
</p>

djlint-rs is a drop-in replacement for
[djLint](https://github.com/djlint/djLint) 1.54.11:

- **Same results.** The same findings and the same formatted files, checked
  against djLint itself on [every change](#how-parity-is-checked).
- **Same settings.** The same flags, configuration files, profiles, ignore
  comments and exit codes. To switch, change the command.
- **One binary.** It needs no Python, and runs on Linux, macOS and Windows.
- **Everywhere you work.** On the command line, in
  [pre-commit](#pre-commit), and in your [editor](#editors) through a language
  server.
- **All of djLint's template languages.** Django, Jinja, Nunjucks, Twig,
  Handlebars, Go, Liquid, Mako, Tera, Askama and Angular.

```
djlint-rs templates/ --profile django              # lint
djlint-rs templates/ --profile django --check      # show what formatting would change
djlint-rs templates/ --profile django --reformat   # format in place
```

## Speed

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/marcsanz-dev/djlint-rs/main/assets/benchmark-dark.svg">
    <img alt="Bar chart of the times in the table below" src="https://raw.githubusercontent.com/marcsanz-dev/djlint-rs/main/assets/benchmark-light.svg" width="820">
  </picture>
</p>

<details>
<summary>The same figures as a table, and how they were measured</summary>

| `--profile django` | djLint 1.54.9 | djlint-rs | |
|---|---:|---:|---:|
| Lint 869 templates | 5.4 s | 0.20 s | **26x** |
| Check the formatting of 869 templates | 6.8 s | 0.26 s | **26x** |
| Lint 8,690 templates | 19.7 s | 1.8 s | **11x** |
| Check the formatting of 8,690 templates | 30.1 s | 2.2 s | **13x** |

Median wall time on Windows 11 with an Intel Core i7-12700KF. djLint, compiled
with mypyc as it comes from PyPI, spreads the files over worker processes. The
869 templates are those of Django, Wagtail and four other projects, and the
8,690 are ten copies of them. On a single thread djlint-rs is still 4 to 10
times faster. [Measure it yourself](#checking-it-yourself) with
`tools/bench.py`.

</details>

## Installation

```
pip install djlint-rs
```

or, with [uv](https://docs.astral.sh/uv/), `uv tool install djlint-rs`, and
`uvx djlint-rs templates/` to run it without installing it. The packages are for
Linux, macOS and Windows, and hold the binary alone.

To switch a project from djLint, replace the command. Its settings stay as
they are.

<details>
<summary>Without Python: a binary, or from source</summary>

Download a binary for Linux, macOS or Windows from the
[releases page](https://github.com/marcsanz-dev/djlint-rs/releases), or build
it with a stable [Rust toolchain](https://rustup.rs) and a C compiler:

```
cargo install --git https://github.com/marcsanz-dev/djlint-rs
```

On Linux and macOS, set `PCRE2_SYS_STATIC=1` for `cargo install` to build in the
version of PCRE2 that djlint-rs is tested with, rather than use the one on the
system.

On macOS, download the binary from the terminal. It is not signed with an Apple
developer certificate, and macOS blocks such programs when a browser downloads
them, but not when `curl` does:

```
curl -fsSL https://github.com/marcsanz-dev/djlint-rs/releases/download/v0.1.2/djlint-rs-v0.1.2-aarch64-apple-darwin.tar.gz | tar -xz
```

That one is for Apple silicon; for Intel, write `x86_64` in place of `aarch64`.
If you have used a browser already, run `xattr -d com.apple.quarantine djlint-rs`
in the folder of the binary.

</details>

### pre-commit

```yaml
repos:
  - repo: https://github.com/marcsanz-dev/djlint-rs-pre-commit
    rev: v0.1.2
    hooks:
      - id: djlint-rs-reformat-django
      - id: djlint-rs-django
```

The first hook formats and the second one lints. There is a pair for each
template language: see
[djlint-rs-pre-commit](https://github.com/marcsanz-dev/djlint-rs-pre-commit),
which installs the package from PyPI, with nothing to build.

### Editors

`djlint-rs --lsp` is a language server over stdio, which reports findings
while you type and formats documents. It behaves as `djlint --lsp` does, so
any editor set up for that one works by changing the command. For VS Code, see
[how to use it with djLint's extension](https://marcsanz-dev.github.io/djlint-rs/integrations/#vs-code).
In Neovim:

```lua
vim.lsp.config("djlint", {
  cmd = { "djlint-rs", "--lsp" },
  filetypes = { "html", "htmldjango", "jinja" },
  root_markers = { "pyproject.toml", ".djlintrc", ".git" },
})
vim.lsp.enable("djlint")
```

## Usage

The [documentation](https://marcsanz-dev.github.io/djlint-rs/) covers the
[settings](https://marcsanz-dev.github.io/djlint-rs/configuration/), the
[65 rules](https://marcsanz-dev.github.io/djlint-rs/rules/) with an example of
each, and [switching from djLint](https://marcsanz-dev.github.io/djlint-rs/switching/).
[djLint's own](https://djlint.com/docs/getting-started/) applies too.

```
djlint-rs templates/ --include H017,H035 --ignore H006 --statistics
djlint-rs templates/ --lint --check
djlint-rs - --stdin-filename templates/page.html --reformat < page.html
djlint-rs templates/ --sarif > djlint.sarif
```

Settings come from `pyproject.toml` (`[tool.djlint]`), `djlint.toml`,
`.djlint.toml`, `.djlintrc` and `.editorconfig`, with djLint's precedence and
warnings. Custom rules come from `.djlint_rules.yaml`.

It exits with 1 when it finds errors or files to format (0 with `--warn`), and
with 2 on usage errors and files it cannot read, as djLint does.

### What differs

- **Custom rules written in Python cannot run.** Pattern rules in
  `.djlint_rules.yaml` work, and so does `python_module: djlint.rules.H025`
  with any of djLint's own modules; a rule that names a module of yours is
  skipped with a warning.
- **Regular expressions in settings and custom rules** run on PCRE2 rather
  than Python's `regex` module. What patterns commonly use works the same;
  fuzzy matching, `(?V1)` and `\N{NAME}` are refused with an error.
- **Some error messages for broken input** are worded by the Rust parsers
  rather than Python's: malformed TOML, malformed YAML, and invalid regular
  expressions. Where djLint crashes with a traceback, such as on a setting of
  the wrong type, djlint-rs prints an error and exits with 2 too.
- **Tags whose name starts with a letter outside ASCII** depend, in djLint, on
  the version of Python that runs it: each knows the letters of its own
  Unicode. djlint-rs knows those of Python 3.14.

## How parity is checked

Speed matters only if the output stays the same, so every change is compared
with djLint 1.54.11 itself, and CI fails on a single difference.

| What is compared | With | Differences |
|---|---|---:|
| Findings: file, start, end, rule and text | the 1,133 documents that djLint's tests lint, each with its test's options (56,997 findings) | 0 |
| | 869 templates of Django, Wagtail, django-allauth, django-debug-toolbar, crispy-bootstrap5 and Flask-Admin, in several profiles | 0 |
| Formatted files, byte for byte | the 1,833 documents that djLint's tests format, in 170 sets of options | 0 |
| | the same 869 templates | 0 |
| stdout, stderr, exit code and files left behind | 302 command lines: settings files, stdin, output formats, errors, Ctrl+C | 0, but for the messages above |
| Language server | djLint's own server tests, run against djlint-rs | 0 |

Before the first release, the program was also tested as a black box, without
looking at its code, against djLint on projects from GitHub:

- **about 58,000 real templates** of some 400 projects in ten template
  languages, under more than a hundred sets of options: over 500,000
  comparisons of files, output and exit codes, and no template formatted
  differently;
- about 440,000 comparisons on mutated, truncated and generated documents,
  8,000 command lines and 300 editor sessions with unusual settings. They
  turned up differences in rare input, which are fixed;
- **every character of Unicode**, some 1.1 million, in six places of a
  template: none is formatted differently.

### Checking it yourself

It takes Python, [uv](https://docs.astral.sh/uv/) and git.

```
python tools/make_corpus.py          # the reference djLint and the test corpora
cargo build --release

.venv-ref/bin/python -I tools/compare.py --suite djlint-tests
.venv-ref/bin/python -I tools/compare.py corpus --profile django
.venv-ref/bin/python -I tools/compare_format.py --suite format-tests
.venv-ref/bin/python -I tools/compare_format.py corpus --profile django
.venv-ref/bin/python -I tools/compare_cli.py --djlint-repo reference/djLint
.venv-pure/bin/python tools/compare_server.py -n auto
.venv-ref/bin/python -I tools/bench.py corpus --profile django
```

On Windows the interpreters are `.venv-ref/Scripts/python` and
`.venv-pure/Scripts/python`. Any folder of your own templates can stand in for
`corpus`.

## How it works

- **The regular expressions are djLint's own.** `tools/export_patterns.py`
  exports every pattern that its rules, helpers and formatter use to
  `data/djlint_patterns.json`, which is embedded in the binary. They run on
  PCRE2 with JIT; `src/re.rs` rewrites the few constructs that Python's
  `regex` module reads differently.
- **The rest is ported by hand**: 30 of the 65 rules
  ([docs/PORTING.md](https://github.com/marcsanz-dev/djlint-rs/blob/main/docs/PORTING.md)), the formatter
  ([docs/PORTING_FORMATTER.md](https://github.com/marcsanz-dev/djlint-rs/blob/main/docs/PORTING_FORMATTER.md)), the parts of
  js-beautify behind `--format-js` and `--format-css`, the command line as
  click prints it, and the corners of Python's standard library that show in
  the output, from `difflib` to `str.format`.
- **Files are processed in parallel**, on threads instead of djLint's worker
  processes, and patterns are compiled once per run.

## How it was built

I set the goals, the requirements and the checks; the code was written with AI (Claude Code). That is why the results are compared automatically with the original tool.

## Contributing

See [CONTRIBUTING.md](https://github.com/marcsanz-dev/djlint-rs/blob/main/CONTRIBUTING.md). A template that the two tools treat
differently is the most useful thing you can report.

## License

GPL-3.0-or-later, like djLint, whose patterns and logic this project
reproduces. djLint is © Christopher Pickering and its contributors. This is an
independent port, not affiliated with the djLint project. Third-party
software is listed in [LICENSE-THIRD-PARTY](https://github.com/marcsanz-dev/djlint-rs/blob/main/LICENSE-THIRD-PARTY).
