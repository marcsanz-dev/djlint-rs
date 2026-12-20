# Porting a djLint rule module to Rust

djLint defines 65 linter rules. 35 are regular expressions in `rules.yaml`;
djlint-rs runs those patterns unchanged (see `data/djlint_patterns.json`).
The other 30 are Python modules (`djlint/rules/<CODE>.py`). Each one is
ported by hand to `src/rules/<code>.rs`. This guide explains how.

The goal is **exact parity**: for any document, a ported rule reports the
same findings as djLint, with the same start, end and matched text.

## Where the Python source is

The reference djLint (the version in `data/djlint_patterns.json`, field
`djlint_version`) is installed in `.venv-ref`:

    .venv-ref/Lib/site-packages/djlint/rules/<CODE>.py   (the rule)
    .venv-ref/Lib/site-packages/djlint/helpers.py        (shared helpers)
    .venv-ref/Lib/site-packages/djlint/lint.py           (the engine)

djLint's own tests for a rule are in `reference/djLint/tests/test_linter/`.

## The shape of a rule

```rust
//! H014: Found extra blank lines. Port of `djlint/rules/H014.py`.

pub const PORTED: bool = true;

use crate::engine::{Doc, LintError};
use crate::patterns::{Rule, module_re};

pub fn run(rule: &Rule, doc: &Doc) -> Vec<LintError> { ... }
```

Set `PORTED` to `true` once the rule is complete; `--list-unported` reads it.

## Patterns: never copy them

Every compiled regex a rule module (or `helpers.py`) defines at top level is
exported to the JSON with its exact pattern and flags. Use it by name:

| Python                                   | Rust                                              |
|------------------------------------------|---------------------------------------------------|
| `_BLANK_LINES_PATTERN` in `H014.py`      | `module_re("H014", "_BLANK_LINES_PATTERN")`       |
| a pattern in `helpers.py`                | `helper_re("_BRANCHED_BLOCK_PATTERN")`            |
| `config.template_indent_ix_pattern`      | `doc.config.template_indent_ix_pattern()`         |
| `config.tag_unindent_line_ix_pattern`    | `doc.config.tag_unindent_line_ix_pattern()`       |
| `config.template_unindent_ix_pattern`    | `doc.config.template_unindent_ix_pattern()`       |
| `config.attribute_pattern`               | `doc.config.attribute_pattern()`                  |
| `config.<name>_pattern` generally        | `config.<name>_pattern()`, a method of the same name |
| `config.template_indent` (the text)      | `config.tags.template_indent`                     |
| a frozenset of strings in the module     | `module_set("H047", "_ALWAYS_FOCUSABLE")`         |
| a string constant in the module          | `module_str("T002", "SINGLE_QUOTE_MESSAGE")`      |
| `HTML_VOID_ELEMENTS` etc. in `const.py`  | `const_set("HTML_VOID_ELEMENTS")`                 |
| `SKIP_TEMPLATE_TAG` etc. in `const.py`   | `const_str("SKIP_TEMPLATE_TAG")`                  |

`Config` (`src/config/mod.rs`) builds the patterns settings.py builds at
run time from the profile, `custom_blocks`, `custom_html` and
`ignore_blocks`, from the string pieces of settings.py the exporter writes
(`settings_str`, `config_literal`), so they follow a project's settings as
djLint's do. `TagPatterns` (`src/config/tags.rs`) holds their texts; the
`*_pattern()` methods compile them once per run.

A pattern a rule builds at run time (an f-string) has to be built in Rust
from the same pieces; compile it once with `std::sync::LazyLock<Re>` and
`Re::new(pattern, flags)`, where `flags` are Python's values
(`crate::re::flags::{I, M, S, X}`).

`Re` (in `src/re.rs`) wraps PCRE2, which reads Python `regex` syntax:

| Python                        | Rust                                                       |
|-------------------------------|------------------------------------------------------------|
| `p.finditer(html)`            | `p.find_iter(html)` → `Span { start, end }`                |
| `p.finditer(html)` with groups| `p.captures_all(html)` → `Vec<Caps>`                       |
| `p.search(html, pos)`         | `p.find_at(html, pos)` / `p.captures_at(html, pos)`        |
| `p.match(text)`               | `p.match_start(text)` (only at offset 0)                   |
| `p.match(text, pos, endpos)`  | `p.match_at(text, pos, endpos)` → `Caps`; span only: `p.match_span_at(text, pos)` |
| `for m in p.finditer(t): ... break` | `p.captures_each(t, \|caps\| { ...; keep_going })`   |
| `bool(p.search(text))`        | `p.is_match(text)`                                         |
| `m.group(1)`                  | `caps.text(html, 1)`, span: `caps.get(1)`                  |
| `m.group("name")`             | `caps.named(p, html, "name")`, span: `caps.named_span(p, "name")` |

`p.search(html, pos)` in Python still sees text before `pos` for a
lookbehind, and so does `find_at`. Do not slice the text instead.

`find_iter`, `captures_all` and `captures_each` follow Python's `finditer`
exactly, empty matches included. Every `Re` keeps one capture buffer per
thread, so calling it in a loop costs no allocation: never build capture
buffers yourself.

## Offsets are bytes

Python indexes strings by character; djlint-rs indexes by byte. Every span,
`find`, slice and comparison stays consistent as long as you use byte
offsets everywhere and never mix in a character count. Positions are
converted to `line:column` (characters, as djLint reports them) only by
`doc.pos(offset)`.

- `html.find(x, start)` → `html[start..].find(x).map(|i| i + start)`
- `len(s)` used as an offset → `s.len()` (bytes)
- `s[:20]` of reported text → `crate::text::take_chars(s, 20)`
- `s.strip()` → `crate::text::py_strip(s)`; `c.isspace()` → `crate::text::py_isspace(c)`
- `s.lower()` → `s.to_lowercase()`; `c.isalpha()` → `c.is_alphabetic()`
- the character at a byte offset → `crate::text::char_at(html, i)`

## Python helpers and their Rust names

| Python (`djlint.helpers` / `djlint.lint`)     | Rust                                       |
|-----------------------------------------------|--------------------------------------------|
| `get_line(offset, line_ends)`                 | `doc.pos(offset)` → `Position`             |
| `overlaps_ignored_block(config, html, m)`     | `doc.overlaps_ignored_block(span)`         |
| `inside_ignored_rule(config, html, m, name)`  | `doc.inside_ignored_rule(span, &rule.name)`|
| `inside_ignored_linter_block(config, html, m)`| `doc.inside_ignored_linter_block(span)`    |
| the three above, or-ed                        | `doc.is_ignored(span, &rule.name)`         |
| `inside_html_attribute(html, m)`              | `doc.inside_html_attribute(span)`          |
| `ends_inside_html_attribute(html, m)`         | `doc.ends_inside_html_attribute(span)`     |
| `inside_template_block(config, html, m)`      | `doc.inside_template_block(span)`          |
| `lint_ignored_block_spans(config, html)`      | `doc.lint_ignored_block_spans()`           |
| `child_of_unformatted_block(config, html, m)` | `doc.child_of_unformatted_block(span)`     |
| `child_of_ignored_block(config, html, m)`     | `doc.child_of_ignored_block(span)`         |
| `tokenize_markup(html)`                       | `doc.markup_tags()` (cached)               |
| `tokenize_tags(html)`                         | `doc.tags()` (cached) or `crate::tokenizer::tokenize_tags(text)` |
| `mask_raw_text_bodies(html, comments=...)`    | `crate::helpers::mask_raw_text_bodies(html, comments)` |
| `read_django_template(html)`                  | `doc.django_template()` (cached)           |
| `branched_blocks(html)`                       | `doc.branched_blocks()` (cached)           |
| `branch_context(blocks, pos)`                 | `crate::helpers::branch_context(blocks, pos)` |
| `mutually_exclusive(a, b)`                    | `crate::helpers::mutually_exclusive(&a, &b)` |
| `Span(start, end)`                            | `crate::re::Span { start, end }`           |
| `TagToken`                                    | `crate::tokenizer::TagToken`; `token.name(html)` |
| `config.profile`, `config.quote_style`, ...   | `doc.config.profile`, `doc.config.quote_style`, ... |

## Building findings

```rust
// the usual case: code and message of the rule, end = end of the span,
// match = the span's text stripped and cut to 20 characters
errors.push(doc.error(rule, span, doc.match_text(span)));

// anything else: fill the struct
errors.push(LintError {
    code: rule.name.clone(),
    line: doc.pos(start),
    end: Some(doc.pos(end)),        // or None: the engine then ends it after the match text
    match_text: some_text.to_string(),
    message: rule.message.clone(),  // or another message the module uses
});
```

The engine removes duplicates and trims trailing whitespace from the end of
every finding, as `lint.py` does, so a rule does not need to.

## Checking parity

Build, then compare against djLint on real templates and on the documents
djLint's own test suite lints:

    cargo build --release
    .venv-ref/Scripts/python -I tools/compare.py --suite djlint-tests --only H014
    .venv-ref/Scripts/python -I tools/compare.py corpus --profile django --only H014
    .venv-ref/Scripts/python -I tools/compare.py corpus --only H014

A rule is done when every line reads `missing 0, extra 0`. Also add a few
unit tests (`#[cfg(test)]`) for the tricky cases you met.

## Checking speed

`DJLINT_RS_PROFILE=1` prints the time spent in each rule over the run.
With `RAYON_NUM_THREADS=1` that is plain CPU time; a rule whose total grows
much faster than the others when threads are added is contending for
something shared (a lock, an allocation in a hot loop).

    RAYON_NUM_THREADS=1 DJLINT_RS_PROFILE=1 target/release/djlint-rs corpus --profile django --quiet
