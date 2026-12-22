# Contributing

djlint-rs does what djLint does, only faster. A change is right when both
tools still give the same output, so most of the work is comparing them.

## Set up

You need a stable Rust toolchain, a C compiler (PCRE2 and mimalloc are built
from source), and, for the comparisons, [uv](https://docs.astral.sh/uv/) and
git.

```
cargo build --profile fast        # quick to rebuild; --release for benchmarks
cargo test --release
python tools/make_corpus.py       # the reference djLint and the test corpora
```

## Before you open a pull request

```
cargo fmt
cargo clippy --release --all-targets -- -D warnings
cargo test --release
```

and the comparisons for what you touched, listed in the
[README](README.md#checking-it-yourself). CI runs all of them.

The [documentation](https://marcsanz-dev.github.io/djlint-rs/) is in `docs/`.
`tools/make_docs.py` writes the pages of the rules and the options from the
program. To see the site while you edit it:

```
uvx --from "mkdocs==1.6.1" --with "mkdocs-material==9.8.3" mkdocs serve
```

After changing a dependency, run `python tools/third_party_licenses.py`.

## Found a difference?

Please open an issue with the smallest template that shows it, the command
line and both outputs. If djLint itself is wrong, report it to
[djLint](https://github.com/djlint/djLint/issues): djlint-rs follows djLint,
bugs included, so that switching changes nothing.

## Where things are

| Path | What |
|---|---|
| `src/rules/` | the 30 rules djLint writes in Python; the other 35 are patterns in `data/` |
| `src/format/` | the formatter, one module per stage |
| `src/beautify/` | the port of js-beautify behind `--format-js` and `--format-css` |
| `src/config/`, `src/cli.rs` | settings files and command line |
| `src/re.rs`, `src/pcre.rs` | Python regular expressions on PCRE2 |
| `src/server/` | the language server |
| `data/djlint_patterns.json` | everything exported from djLint by `tools/export_patterns.py` |
| `tools/` | comparison, benchmark and corpus scripts, and those that write the images of the README and pages of `docs/` |

[docs/PORTING.md](docs/PORTING.md) explains how the rules were ported and
[docs/PORTING_FORMATTER.md](docs/PORTING_FORMATTER.md) the formatter.

## Following a new djLint release

1. Update djLint in `.venv-ref` and `reference/`, and run
   `tools/export_patterns.py`.
2. `git diff data/` shows the rules and patterns that changed; compare the
   Python modules between the two tags for the rest.
3. Run the comparisons and port until they agree.
