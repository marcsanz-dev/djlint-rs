# djlint-rs

A linter and formatter for HTML templates. It is
[djLint](https://github.com/djlint/djLint) 1.54.11 written again in Rust: the
same findings and the same formatted files, 11 to 26 times faster in
[its benchmarks](parity.md#speed).

```
pip install djlint-rs
```

Take this template, `page.html`:

```html+django
<h1 >{{title}}</h1>
<img src="logo.png">
```

The linter says what is wrong with it:

```console
$ djlint-rs page.html --profile django
T001 1:5 Variables should be wrapped in a whitespace. {{title}}
H013 2:0 Img tag should have an alt attribute. <img src="logo.png">
```

The formatter fixes what is about layout:

```console
$ djlint-rs page.html --profile django --reformat
-<h1 >{{title}}</h1>
+<h1>{{ title }}</h1>
```

It knows the templates of Django, Jinja, Nunjucks, Twig, Handlebars, Mustache,
Go, Liquid, Mako, Tera, Askama and Angular.

## Where to go next

- **You use djLint already**: [switching](switching.md) is a change of command.
- **You are new to both**: [install it](installation.md), then see
  [how it is used](usage.md) and set the [profile](configuration.md#profiles)
  of your template language.
- **You want it to run by itself**: in your
  [editor, pre-commit or CI](integrations.md).
