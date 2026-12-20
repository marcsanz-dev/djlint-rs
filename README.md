# djlint-rs

A fast, drop-in replacement for [djLint](https://github.com/djlint/djLint)'s
linter, written in Rust.

djLint lints HTML templates (Django, Jinja, Nunjucks, Handlebars, Go
templates, Angular, Liquid). djlint-rs reports **exactly the same findings**,
with the same positions, messages and output format, takes the same flags
and reads the same configuration files, and is much faster.

```
djlint-rs templates/ --profile django
```

<!-- BENCHMARK -->

## Exact parity, checked on every change

Speed matters only if the findings stay the same. Every change is checked
against djLint itself on two corpora (`tools/compare.py`):

- **djLint's own test suite**: the 1,133 documents its 3,400 tests lint, each
  with the options the test used. They hold the edge cases djLint's
  maintainers found worth a test.
- **About 870 real templates** from Django, Wagtail, django-allauth,
  django-debug-toolbar, crispy-bootstrap5 and Flask-Admin, linted with the
  `django`, `jinja` and default profiles.

Every finding is compared on its file, start, end, rule and matched text.
CI fails on a single difference.

<!-- PARITY -->

## How it works

- **The regex rules run djLint's own patterns.** 35 of djLint's 65 rules are
  regular expressions in `rules.yaml`. `tools/export_patterns.py` exports
  them, and every pattern the Python rule modules and helpers compile, from
  the installed djLint to `data/djlint_patterns.json`, which is embedded in
  the binary. They run on PCRE2 with JIT, which reads Python `regex` syntax;
  `src/re.rs` fixes the few constructs that differ (Python `\uXXXX`
  escapes, an unbounded lookbehind, and one pattern that backtracks
  exponentially without Python `regex`'s safeguards).
- **The other 30 rules are hand ports** of djLint's Python modules, one file
  each in `src/rules/`, following [docs/PORTING.md](docs/PORTING.md).
- **Byte offsets inside, character columns outside.** Matching works on
  UTF-8 bytes; positions are converted to djLint's line and character
  column only for output.
- **Files are linted in parallel** with rayon.

## Usage

djlint-rs takes djLint's linting flags and reads its configuration from
`pyproject.toml` (`[tool.djlint]`), `djlint.toml`, `.djlint.toml` or
`.djlintrc`.

```
djlint-rs PATH... [--profile django|jinja|nunjucks|handlebars|golang|angular|liquid|html|all]
                  [--include H017,H035] [--ignore H006] [--extension html.j2]
                  [--exclude PATTERN] [--extend-exclude PATTERN] [--use-gitignore]
                  [--per-file-ignores FILE CODES] [--linter-output-format FORMAT]
                  [--statistics] [--warn] [--quiet]
```

It exits with 1 when it finds errors (0 with `--warn`), as djLint does.
Formatting (`--reformat`, `--check`) is not implemented: djlint-rs is a
linter only.

## Building

```
cargo build --release
```

## Checking parity yourself

```
python tools/make_corpus.py          # reference djLint, corpora, test inputs (needs uv and git)
cargo build --release
.venv-ref/Scripts/python -I tools/compare.py --suite corpus/djlint-tests
.venv-ref/Scripts/python -I tools/compare.py corpus --profile django
.venv-ref/Scripts/python -I tools/bench.py corpus --profile django
```

(On Linux and macOS the interpreter is `.venv-ref/bin/python`.)

## License

GPL-3.0-or-later, like djLint, whose rule patterns and logic this project
reproduces. djLint is © Christopher Pickering and its contributors.
