# Usage

Give it files or folders. In folders it looks for `.html` files, or for those
with another extension with `-e`.

```
djlint-rs templates/ --profile django              # lint
djlint-rs templates/ --profile django --check      # show what formatting would change
djlint-rs templates/ --profile django --reformat   # format the files in place
```

`--profile` says which [template language](configuration.md#profiles) it is.
[Put it in a settings file](configuration.md) and you won't have to repeat it.

## Lint

A finding has the code of its [rule](rules.md), the line and the column, what is
wrong, and the text it is about:

```
H013 2:0 Img tag should have an alt attribute. <img src="logo.png">
```

Choose the rules with `--ignore` and `--include`, and count what they find with
`--statistics`:

```
djlint-rs templates/ --ignore H021,H030 --include H017 --statistics
```

`--linter-output-format` changes the layout of each finding, for tools that read
them:

```console
$ djlint-rs page.html --linter-output-format "{filename}:{line}: {code} {message}"
page.html:2:0: H013 Img tag should have an alt attribute.
```

## Format

`--check` shows the changes as a diff and leaves the files alone. `--reformat`
writes them. Add `--lint` to either to lint in the same run.

The contents of `<style>` and `<script>` are formatted only when you ask for it:

```
djlint-rs templates/ --reformat --format-css --format-js
```

The [options](options.md) set the indentation, the line length, the quotes and
the rest.

## Leave code alone

Between `djlint:off` and `djlint:on`, nothing is linted or formatted:

```html+django
{# djlint:off #}
   <p>As   I wrote it.</p>
{# djlint:on #}
```

With codes after it, `djlint:off` only silences those rules:

```html+django
{# djlint:off H021 #}
<p style="color: {{ colour }}">Hello</p>
{# djlint:on #}
```

Any kind of comment works: `<!-- djlint:off -->`,
`{% comment %} djlint:off {% endcomment %}`, `{{!-- djlint:off --}}` and
`{{/* djlint:off */}}`.

## Read from stdin

With `-`, the template comes from stdin and the result goes to stdout.
`--stdin-filename` says which file it stands for, so that its settings apply:

```
djlint-rs - --stdin-filename templates/page.html --reformat < page.html
```

## Exit codes

| Code | Meaning |
|---:|---|
| 0 | Nothing to report, or `--warn` was given |
| 1 | There are findings, or files to format |
| 2 | Wrong options, or a file that can't be read |
