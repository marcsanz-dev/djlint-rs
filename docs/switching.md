# Switching from djLint

Change the command from `djlint` to `djlint-rs`. The options, the settings
files, the ignore comments and the exit codes stay as they are.

| Where | With djLint | With djlint-rs |
|---|---|---|
| Requirements | `djlint` | `djlint-rs` |
| Command line, CI | `djlint templates/ --lint` | `djlint-rs templates/ --lint` |
| pre-commit, `repo` | `https://github.com/djlint/djLint` | `https://github.com/marcsanz-dev/djlint-rs-pre-commit` |
| pre-commit, `id` | `djlint-django` | `djlint-rs-django` |
| Editor | `djlint --lsp` | `djlint-rs --lsp` |
| `pyproject.toml` | `[tool.djlint]` | no change |
| Templates | `{# djlint:off #}` | no change |

Both can be installed at once, so you can compare them on your own templates
before you decide:

```
djlint templates/ --check > before.txt
djlint-rs templates/ --check > after.txt
```

djlint-rs follows djLint **1.54.11**. If you come from an older version, the
differences you see are most likely those between that version and 1.54.11:
update djLint first, and then switch.

## What differs

**Custom rules written in Python cannot run.** A rule of
`.djlint_rules.yaml` that names a Python module of yours is skipped with a
warning. [Pattern rules](configuration.md#rules-of-your-own) work, and so do
rules that name one of djLint's own modules, such as `djlint.rules.H025`.

**Regular expressions in settings and custom rules** run on PCRE2 rather than on
Python's `regex` module. What patterns commonly use works the same. Fuzzy
matching, `(?V1)` and `\N{NAME}` are refused with an error.

**Some error messages for broken input** have other words: malformed TOML,
malformed YAML and invalid regular expressions. Where djLint crashes with a
traceback, such as on a setting of the wrong type, djlint-rs prints an error and
exits with 2 too.

**Tags whose name starts with a letter outside ASCII** depend, in djLint, on the
version of Python that runs it, since each knows the letters of its own Unicode.
djlint-rs knows those of Python 3.14.

**There is no Python API.** `import djlint` is for djLint only.

Anything else is a bug.
[Report it](https://github.com/marcsanz-dev/djlint-rs/issues) with the smallest
template that shows it, the command line and both outputs.
