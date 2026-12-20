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

| Templates                               | djLint  | djlint-rs | Speed-up  |
|-----------------------------------------|--------:|----------:|----------:|
| 869 real templates (0.9 MB)             | 1.62 s  | 0.072 s   | **22.5x** |
| The same, ten times over (8,690 files)  | 5.13 s  | 0.37 s    | **13.9x** |
| One 27 KB template                      | 0.55 s  | 0.037 s   | **14.9x** |

`--profile django`, median of several runs, both tools on every core (djLint
spreads files over worker processes; djlint-rs over threads). Intel Core
i7-12700KF (12 cores, 20 threads), Windows 11, djLint 1.54.9 on Python
3.12. Reproduce with `tools/bench.py`.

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

The command line is checked the same way (`tools/compare_cli.py`): about 170
command lines, run by both tools in small projects with `pyproject.toml`,
`djlint.toml`, `.djlintrc`, `.editorconfig`, custom rules, stdin, every
output format and many error cases, plus the command lines of djLint's own
configuration tests. stdout, stderr and the exit code must match byte for
byte.

Current status: **all 65 rules ported, zero differences**.

| Run                                                         | Findings | Differences |
|-------------------------------------------------------------|---------:|------------:|
| djLint's test inputs, with each test's options              |   56,997 |           0 |
| Real templates, profiles django, jinja, nunjucks, handlebars, golang, angular, all and html | 177 to 844 per profile | 0 |
| Real templates, django, with the 14 opt-in rules enabled     |    1,687 |           0 |

The rule ports were also fuzzed against djLint on mutated templates
(dropped closing tags, quotes and comment ends, injected snippets) with no
difference.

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

djlint-rs takes every djLint flag (`djlint-rs --help` prints djLint's help)
and reads the same settings, with the same precedence and the same
warnings: `pyproject.toml` (`[tool.djlint]`), `djlint.toml`, `.djlint.toml`
or `.djlintrc`, merged with a `--configuration` file
(`--prefer-configuration` lets that file win), and `.editorconfig`.

```
djlint-rs templates/ --profile django
djlint-rs templates/ --include H017,H035 --ignore H006 --statistics
djlint-rs - --stdin-filename templates/page.html < page.html
djlint-rs templates/ --sarif > djlint.sarif
```

Supported, as in djLint:

- every setting and flag that affects linting, including `custom_blocks`,
  `custom_html`, `ignore_blocks`, `require_pragma`, `files`,
  `per-file-ignores`, `exclude`/`extend_exclude` and `--use-gitignore`;
- custom rules from `.djlint_rules.yaml` or `--rules FILE`. A rule built on
  one of djLint's bundled modules (`python_module: djlint.rules.H025`)
  runs; a rule that needs your own Python module cannot run in Rust, so
  djlint-rs warns and skips it;
- reading from stdin (`-`, with `--stdin-filename`);
- the console report (`--linter-output-format` with Python's `str.format`
  rules, `--statistics`), GitHub annotations (`--github-output`, on by
  default when `GITHUB_ACTIONS` is set) and SARIF (`--sarif`).

It exits with 1 when it finds errors (0 with `--warn`) and with 2 on usage
errors and unreadable files, as djLint does.

Not supported yet: formatting (`--reformat`, `--check`) and the language
server (`--lsp`); djlint-rs parses these flags and their settings, says so
and exits with 2.

Known differences, all in error messages for broken input: a malformed
TOML file, a malformed YAML rules file and an invalid regular expression are
reported in the words of the Rust parsers rather than Python's. Where djLint
crashes with a traceback (a `linter_output_format` that fails while it is
filled in, for instance), djlint-rs prints the same exception and exit code
without the traceback lines.

## Building

```
cargo build --release
```

## Checking parity yourself

```
python tools/make_corpus.py          # reference djLint, corpora, test inputs (needs uv and git)
cargo build --release
.venv-ref/Scripts/python -I tools/compare.py --suite djlint-tests
.venv-ref/Scripts/python -I tools/compare.py corpus --profile django
.venv-ref/Scripts/python -I tools/compare.py corpus --profile django --custom-blocks toc --rules my_rules.yaml
.venv-ref/Scripts/python -I tools/compare.py corpus --stdin --limit 100
.venv-ref/Scripts/python -I tools/compare_cli.py --djlint-repo reference/djLint
.venv-ref/Scripts/python -I tools/bench.py corpus --profile django
```

(On Linux and macOS the interpreter is `.venv-ref/bin/python`.)

## License

GPL-3.0-or-later, like djLint, whose rule patterns and logic this project
reproduces. djLint is © Christopher Pickering and its contributors.
