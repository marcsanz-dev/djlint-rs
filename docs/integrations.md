# Editors and CI

## pre-commit

```yaml
repos:
  - repo: https://github.com/marcsanz-dev/djlint-rs-pre-commit
    rev: v0.1.2
    hooks:
      - id: djlint-rs-reformat-django
      - id: djlint-rs-django
```

The first hook formats and the second one lints. There is a pair for each of
these, and `djlint-rs-reformat` and `djlint-rs` for no profile:

`django` · `jinja` · `nunjucks` · `handlebars` · `liquid` · `golang` · `tera` ·
`askama` · `mako`

They install djlint-rs from PyPI, already built. To build it from source instead,
which takes a minute or two and a C compiler, use
`https://github.com/marcsanz-dev/djlint-rs` as the `repo`: it has the same hooks.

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

### VS Code

Install djLint's own extension,
[monosans.djlint](https://marketplace.visualstudio.com/items?itemName=monosans.djlint),
and `pip install djlint-rs` 0.1.2 or later. Then name the program in
`settings.json`:

```json
{
  "djlint.executablePath": "djlint-rs",
  "djlint.enableLinting": true
}
```

If `djlint-rs` is not on the PATH, give its full path. The extension's other
settings work as they do with djLint. **djLint: Show Logs**, in the command
palette, says which program it is using. It runs the djLint that comes with the
extension when it does not find yours.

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
