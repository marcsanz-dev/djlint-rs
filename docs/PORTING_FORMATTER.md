# Porting the formatter

`src/format/` is djLint's formatter (`djlint/reformat.py` and
`djlint/formatter/*.py`), one Rust module per Python module. Read
[PORTING.md](PORTING.md) first: patterns by name, byte offsets, `Re`, `Doc`
and the Python string helpers work the same way here.

The goal is **exact parity**: every document comes out byte for byte as
djLint writes it, with every option.

## The pipeline

`format()` in `src/format/mod.rs` mirrors `formatter()` in `reformat.py`. A
stage is a function from the document (and `Config`) to the document.

| Python | Rust |
|---|---|
| `X_PATTERN` at the top of `formatter/expand.py` | `python_re("formatter/expand", "X_PATTERN")` |
| a string there | `python_str("formatter/expand", "NAME")` |
| a set of strings there | `python_set("formatter/js", "_CODE_TYPES")` |
| `pattern.sub(function, html)` | `re.sub(html, \|caps\| ...)` |
| `inside_ignored_block(config, html, m)` and the like | methods of `Doc::new(html, config)`, built once per document |
| the line checks of `helpers.py` (`is_ignored_block_opening`...), `mask_template_tags` | `src/format/blocks.rs` |
| `config.<option>` | `config.<option>`; patterns are methods |
| `s.lstrip()`, `s.rstrip()`, `s.splitlines()` | `text::py_lstrip`, `py_rstrip`, `py_splitlines` |

djLint's helpers cache what they compute per document. Here a `Doc` holds
it, so create one `Doc` per document and pass it on, never one per match.
A length djLint compares with a limit (`max_line_length`...) counts
characters: use `text::char_len`.

## Checking a stage

`tools/format_stages.py` runs the real djLint with every stage wrapped and
records what each call received and returned, in `format-stages/`:

    .venv-pure/Scripts/python -I tools/format_stages.py format-stages/tests --suite format-tests
    .venv-pure/Scripts/python -I tools/format_stages.py format-stages/corpus-django corpus --flags "--profile django"

`tools/compare_stages.py` replays those calls through the Rust stage, so a
stage can be checked before the ones around it exist:

    cargo build --profile fast --features debug-stages
    DJLINT_RS=target/fast/djlint-rs.exe .venv-ref/Scripts/python -I tools/compare_stages.py expand_html

`format_attributes`, which indenting and condensing call for each tag, is
recorded as a stage too, and so is `unified_diff`, the diff that `--check`
shows of each document.

## Checking the whole formatter

    .venv-ref/Scripts/python -I tools/compare_format.py --suite format-tests
    .venv-ref/Scripts/python -I tools/compare_format.py corpus --profile django
