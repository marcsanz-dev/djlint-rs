# Configuration

djlint-rs reads the settings files of djLint. Put yours in the root of the
project:

=== "pyproject.toml"

    ```toml
    [tool.djlint]
    profile = "django"
    ignore = ["H021", "H030"]
    max_line_length = 100
    format_css = true

    [tool.djlint.per-file-ignores]
    "templates/emails/" = "H013,H050"
    ```

=== "djlint.toml"

    ```toml
    profile = "django"
    ignore = ["H021", "H030"]
    max_line_length = 100
    format_css = true

    [per-file-ignores]
    "templates/emails/" = "H013,H050"
    ```

=== ".djlintrc"

    ```json
    {
      "profile": "django",
      "ignore": ["H021", "H030"],
      "max_line_length": 100,
      "format_css": true,
      "per-file-ignores": { "templates/emails/": "H013,H050" }
    }
    ```

Settings have the names of the [options](options.md), with underscores. The keys
of `per-file-ignores` are regular expressions, searched for in the path of each
file.

## Which file is read

The search starts in the folder of the first path given and goes up, no further
than the root of the repository. It stops at the first folder with settings, and
reads one file there: `pyproject.toml` if it has a `[tool.djlint]` table, then
`djlint.toml` or `.djlint.toml`, then `.djlintrc`.

Options on the command line win over the file. `--configuration` names a file
with settings for every project, over which those of the project win.

Without `indent` or `max_line_length`, `indent_size` and `max_line_length` come
from `.editorconfig`.

## Profiles

The profile is the language of the templates. It decides how their syntax is
formatted and which [rules](rules.md) run.

| Profile | For |
|---|---|
| `django` | Django |
| `jinja` | Jinja, MiniJinja |
| `nunjucks` | Nunjucks, Twig |
| `handlebars` | Handlebars, Mustache |
| `golang` | Go templates: Hugo, Helm |
| `liquid` | Liquid: Shopify, Jekyll, Eleventy |
| `tera` | Tera, Zola |
| `askama` | Askama |
| `mako` | Mako |
| `angular` | Angular |
| `html` | HTML with no templates |
| `all` | Every language at once |

Without one, files are formatted as with `all` and linted with the rules of
`html`, so set it to have the rules of your language too.

## Rules of your own

Put them in `.djlint_rules.yaml`, next to the settings. Each one reports what
its regular expressions match:

```yaml
- rule:
    name: C001
    message: Use the shop's own button.
    flags: re.I
    patterns:
      - <button[^>]*class="btn
```

The first letter of the name decides which profiles run it, as with the
[rules of djLint](rules.md). Another letter, such as C, runs under all of them.

djLint can also run rules written in Python; djlint-rs
[cannot](switching.md#what-differs).
