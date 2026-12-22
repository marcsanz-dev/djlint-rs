# Editors and CI

## pre-commit

```yaml
repos:
  - repo: https://github.com/marcsanz-dev/djlint-rs
    rev: v0.1.1
    hooks:
      - id: djlint-rs-reformat-django
      - id: djlint-rs-django
```

The first hook formats and the second one lints. There is a pair for each of
these, and `djlint-rs-reformat` and `djlint-rs` for no profile:

`django` · `jinja` · `nunjucks` · `handlebars` · `liquid` · `golang` · `tera` ·
`askama` · `mako`

pre-commit builds djlint-rs from source the first time, which takes a minute or
two and a C compiler. To use the package from PyPI instead, with no compiler:

```yaml
repos:
  - repo: local
    hooks:
      - id: djlint-rs
        name: djlint-rs
        entry: djlint-rs --profile django
        language: python
        additional_dependencies: ["djlint-rs==0.1.1"]
        types_or: [html]
```

## GitHub Actions

Findings show up on the lines of the pull request, with no settings:

```yaml
- uses: actions/checkout@v7
- uses: astral-sh/setup-uv@v10.4.2
- run: uvx djlint-rs templates/ --profile django --lint --check
```

For the Security tab of the repository, write them as SARIF and upload the file,
from a job with the `security-events: write` permission:

```yaml
- run: uvx djlint-rs templates/ --profile django --warn --sarif > djlint.sarif
- uses: github/codeql-action/upload-sarif@v4
  with:
    sarif_file: djlint.sarif
```

## Editors

`djlint-rs --lsp` is a language server over stdio. It reports findings while you
type and formats documents. It behaves as `djlint --lsp` does, so an editor that
is set up for djLint only needs the other command.

### Neovim

For version 0.11 or later:

```lua
vim.lsp.config("djlint", {
  cmd = { "djlint-rs", "--lsp" },
  filetypes = { "html", "htmldjango", "jinja" },
  root_markers = { "pyproject.toml", "djlint.toml", ".djlintrc", ".git" },
})
vim.lsp.enable("djlint")
```

### Helix

In `languages.toml`:

```toml
[language-server.djlint-rs]
command = "djlint-rs"
args = ["--lsp"]

[[language]]
name = "htmldjango"
language-servers = ["djlint-rs"]
```

### Other editors

Any editor that lets you add a language server can run `djlint-rs --lsp`. djLint
explains [how in several of them](https://djlint.com/docs/integrations/): follow
its steps with the command changed.
