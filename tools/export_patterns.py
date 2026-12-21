"""Export djLint's rules, patterns, settings pieces and command line.

The Rust port embeds the JSON this writes, so every pattern is the exact
string djLint compiles and every option the exact one djLint declares, not
a hand copy that can drift. It writes:

- the rules of rules.yaml;
- for each module djlint-rs mirrors (settings.py, helpers.py, const.py,
  src.py, output.py, lint.py, every formatter module and every rule module), every top-level
  compiled pattern, tuple of patterns, string, collection of strings and
  mapping of strings. The pieces settings.py assembles its Config patterns
  from (`_INDENT_TEMPLATE_TAGS`, `_BREAK_HTML_TAGS`, `_GOLANG_BLOCK_OPEN`...)
  are among them, so the Rust Config builds them the same way;
- with `--config-samples`, instead of all that: the attributes a Config
  builds at run time, for each profile and a few custom_blocks, custom_html
  and ignore_blocks settings, which the Rust unit tests compare their own
  Config against (data/djlint_config_samples.json);
- `config_literals`: the string literals Config.__init__ joins its
  patterns with, read from the source;
- `cli`: every option of the command line, with its names, type, metavar,
  help line and section, from which djlint-rs builds its own;
- `yaml_resolvers`: how PyYAML types plain scalars, for reading
  `.djlint_rules.yaml` as djLint does.

    .venv-ref/Scripts/python -I tools/export_patterns.py > data/djlint_patterns.json
    .venv-ref/Scripts/python -I tools/export_patterns.py --config-samples > data/djlint_config_samples.json
"""

from __future__ import annotations

import ast
import importlib
import importlib.metadata
import json
import sys
import tempfile
import textwrap
from pathlib import Path
from types import MappingProxyType

import click
import regex
import yaml

import djlint
from djlint import _cli, const, helpers, lint, output, settings, src
from djlint.lint import build_flags

FORMATTER_MODULES = (
    "attribute_values",
    "attributes",
    "beautifier",
    "class_attributes",
    "compress",
    "condense",
    "css",
    "endblocks",
    "entities",
    "expand",
    "indent",
    "js",
    "load_tags",
    "mako",
)

# Module-level strings whose value comes from iterating a set, so their
# order changes from one Python process to the next. djlint-rs builds them
# from the sorted set instead.
SET_ORDERED = {"settings": {"_ALWAYS_SELF_CLOSING_HTML_TAGS"}}


def pattern(compiled) -> dict:
    return {"pattern": compiled.pattern, "flags": int(compiled.flags)}


def is_strings(value) -> bool:
    return isinstance(value, (frozenset, set, tuple, list)) and all(
        isinstance(x, str) for x in value
    )


def is_patterns(value) -> bool:
    return isinstance(value, (tuple, list)) and value and all(
        isinstance(x, regex.Pattern) for x in value
    )


def strings(value):
    return sorted(value) if isinstance(value, (frozenset, set)) else list(value)


def module_values(module, skip=frozenset()) -> dict:
    """Every top-level pattern, string and mapping of strings a module defines."""
    out = {"patterns": {}, "pattern_lists": {}, "strings": {}, "dicts": {}}
    for name, value in vars(module).items():
        if name in skip or name.startswith("__"):
            continue
        if isinstance(value, regex.Pattern):
            out["patterns"][name] = pattern(value)
            continue
        if not name.isupper() and not name.lstrip("_").isupper():
            continue
        if isinstance(value, str):
            out["strings"][name] = value
        elif is_patterns(value):
            out["pattern_lists"][name] = [pattern(p) for p in value]
        elif is_strings(value):
            out["strings"][name] = strings(value)
        elif isinstance(value, (dict, MappingProxyType)) and all(isinstance(k, str) for k in value):
            if all(isinstance(v, str) or is_strings(v) for v in value.values()):
                out["dicts"][name] = {
                    k: (v if isinstance(v, str) else strings(v)) for k, v in value.items()
                }
            elif all(is_patterns(v) for v in value.values()):
                out["pattern_lists"].update(
                    {f"{name}[{k}]": [pattern(p) for p in v] for k, v in value.items()}
                )
    return out


def rule_entry(rule: dict) -> dict:
    out = {
        "name": rule["name"],
        "message": rule["message"],
        "default": rule.get("default", True),
        "exclude": list(rule.get("exclude", [])),
        "skip_in_attributes": bool(rule.get("skip_in_attributes", False)),
    }
    if "python_module" in rule:
        out["python_module"] = rule["python_module"]
    if "patterns" in rule:
        out["flags"] = int(build_flags(rule.get("flags", "re.S")))
        out["patterns"] = list(rule["patterns"])
    return out


# The settings each sample Config is built with, besides a profile.
SAMPLE_SETTINGS = [
    {},
    {"custom_blocks": "toc,example"},
    {"custom_blocks": "trans, card ,", "custom_html": "mjml,mj-body"},
    {"ignore_blocks": "raw,spaceless"},
    {"custom_blocks": "toc", "ignore_blocks": "if", "no_indent_inner_html": True},
]

SAMPLE_STRINGS = (
    "custom_blocks",
    "custom_html",
    "ignore_blocks",
    "indent_html_tags",
    "always_self_closing_html_tags",
    "template_indent",
    "template_unindent",
    "start_template_tags",
    "single_line_template_tags",
    "break_template_tags",
    "break_html_tags",
    "tag_indent",
    "tag_unindent",
    "tag_unindent_line",
    "optional_single_line_template_tags",
    "optional_single_line_html_tags",
    "template_tags",
    "break_before",
    "ignored_inline_blocks",
)

SAMPLE_PATTERNS = (
    "template_indent_ix_pattern",
    "template_indent_imx_pattern",
    "template_unindent_ix_pattern",
    "template_unindent_imx_pattern",
    "tag_unindent_line_ix_pattern",
    "optional_single_line_template_pattern",
    "format_attribute_js_json_pattern",
)


def set_ordered_joins(config) -> list[tuple[str, str]]:
    """The set-ordered joins in a Config's strings, with their sorted spelling.

    Joining the same set the same way in the same process repeats the order
    Config saw, so the joins can be found and replaced.
    """
    names = (
        const.HTML_TAG_NAMES - {"html"} if config.no_indent_inner_html else const.HTML_TAG_NAMES
    )
    return [
        ("|".join(names), "|".join(sorted(names))),
        ("|".join(const.HTML_VOID_ELEMENTS), "|".join(sorted(const.HTML_VOID_ELEMENTS))),
    ]


# Profiles whose patterns differ from the others', checked with every sample setting.
SAMPLE_PROFILES = ("all", "golang", "liquid", "mako", "tera")


def config_samples() -> list[dict]:
    samples = []
    with tempfile.TemporaryDirectory() as tmp:
        for profile in sorted(settings._PROFILES):
            for extra in SAMPLE_SETTINGS if profile in SAMPLE_PROFILES else SAMPLE_SETTINGS[:1]:
                config = settings.Config(tmp, profile=profile, lint=True, **extra)
                joins = set_ordered_joins(config)

                def stable(text: str, joins=joins) -> str:
                    for found, ordered in joins:
                        text = text.replace(found, ordered)
                    return text

                sample = {"profile": profile, "settings": extra}
                for name in SAMPLE_STRINGS:
                    value = getattr(config, name)
                    sample[name] = None if value is None else stable(value)
                for name in SAMPLE_PATTERNS:
                    compiled = getattr(config, name)
                    sample[name] = {"pattern": stable(compiled.pattern), "flags": int(compiled.flags)}
                samples.append(sample)
    return samples


def cli_table() -> dict:
    """The options of djLint's command line, as click declares them."""
    command = _cli.main
    ctx = click.Context(command, info_name="djlint", **command.context_settings)
    params = []
    for param in command.get_params(ctx):
        entry = {
            "name": param.name,
            "kind": "argument" if isinstance(param, click.Argument) else "option",
            "opts": list(param.opts),
            "secondary_opts": list(param.secondary_opts),
            "nargs": param.nargs,
            "multiple": param.multiple,
            "eager": param.is_eager,
            "metavar": param.metavar,
        }
        ptype = param.type
        if isinstance(ptype, click.Choice):
            entry["type"] = "choice"
            entry["choices"] = list(ptype.choices)
        elif isinstance(ptype, click.Path):
            entry["type"] = "path"
            entry["path"] = {
                "exists": ptype.exists,
                "file_okay": ptype.file_okay,
                "dir_okay": ptype.dir_okay,
                "resolve_path": ptype.resolve_path,
                "allow_dash": ptype.allow_dash,
            }
        elif isinstance(ptype, click.types.IntParamType):
            entry["type"] = "integer"
        elif isinstance(ptype, click.Tuple):
            entry["type"] = "tuple"
        elif isinstance(param, click.Option) and param.is_flag:
            entry["type"] = "flag"
        else:
            entry["type"] = "text"
        if isinstance(param, click.Option):
            entry["help_record"] = list(param.get_help_record(ctx))
        params.append(entry)
    return {
        "help": command.help,
        "usage_pieces": command.collect_usage_pieces(ctx),
        "help_sections": [[title, list(names)] for title, names in _cli._HELP_SECTIONS],
        "help_other": list(_cli._HELP_OTHER),
        "help_option_width": _cli._HELP_OPTION_WIDTH,
        "version": importlib.metadata.version("djlint"),
        "params": params,
        # click wraps help text with textwrap, which splits it into chunks
        # with this pattern (break_on_hyphens is on).
        "wordsep_re": {
            "pattern": textwrap.TextWrapper.wordsep_re.pattern,
            "flags": int(textwrap.TextWrapper.wordsep_re.flags) & ~32,
        },
    }


def config_literals() -> dict:
    """The string literals of each assignment in `Config.__init__`, in order.

    Config assembles its patterns from the module-level pieces and from
    short literals written inline, such as the `(?:\\{\\{\\#|\\{%[-+]?)[ ]*(`
    that opens `template_indent`. They are read from the source, so the
    Rust Config joins the same strings. A name assigned more than once gets
    `#2`, `#3`... for the later assignments. (The modules are compiled with
    mypyc, so the source is parsed rather than inspected.)
    """
    source = (Path(djlint.__file__).parent / "settings.py").read_text(encoding="utf-8")
    config = next(
        node
        for node in ast.parse(source).body
        if isinstance(node, ast.ClassDef) and node.name == "Config"
    )
    init = next(
        node for node in config.body if isinstance(node, ast.FunctionDef) and node.name == "__init__"
    )

    def literals(node) -> list[str]:
        found: list[str] = []

        class Visitor(ast.NodeVisitor):
            def visit_Constant(self, constant: ast.Constant) -> None:
                if isinstance(constant.value, str):
                    found.append(constant.value)

        Visitor().visit(node)
        return found

    out: dict[str, list[str]] = {}
    for node in ast.walk(init):
        if isinstance(node, ast.Assign):
            target = node.targets[0]
        elif isinstance(node, (ast.AugAssign, ast.AnnAssign)):
            target = node.target
        else:
            continue
        if found := literals(node.value):
            name = key = ast.unparse(target)
            count = 2
            while key in out:
                key = f"{name}#{count}"
                count += 1
            out[key] = found
    return out


def yaml_resolvers() -> dict:
    """How PyYAML's SafeLoader types a plain scalar (YAML 1.1): for each
    first character, the tags to try in order, with the pattern of each."""
    return {
        ("" if first is None else first): [
            {"tag": tag, "pattern": regexp.pattern, "flags": int(regexp.flags) & ~32}
            for tag, regexp in resolvers
        ]
        for first, resolvers in yaml.SafeLoader.yaml_implicit_resolvers.items()
    }


def main() -> None:
    # The same bytes on every system, whatever its locale.
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    if sys.argv[1:] == ["--config-samples"]:
        json.dump(config_samples(), sys.stdout, ensure_ascii=False, sort_keys=True)
        sys.stdout.write("\n")
        return
    rules_path = Path(djlint.__file__).parent / "rules.yaml"
    raw_rules = yaml.safe_load(rules_path.read_text(encoding="utf-8"))

    rules = []
    rule_modules = {}
    for entry in raw_rules:
        rule = entry["rule"]
        rules.append(rule_entry(rule))
        if "python_module" in rule:
            module = importlib.import_module(rule["python_module"])
            rule_modules[rule["name"]] = module_values(module)

    modules = {
        name: module_values(module, SET_ORDERED.get(name, frozenset()))
        for name, module in (
            ("settings", settings),
            ("helpers", helpers),
            ("const", const),
            ("src", src),
            ("output", output),
            ("lint", lint),
        )
    }
    for name in FORMATTER_MODULES:
        module = importlib.import_module(f"djlint.formatter.{name}")
        # What a module imports from const.py is exported once, there.
        imported = frozenset(k for k in vars(module) if k in vars(const))
        modules[f"formatter/{name}"] = module_values(module, imported)

    data = {
        "djlint_version": importlib.metadata.version("djlint"),
        "rules": rules,
        "profiles": sorted(settings._PROFILES),
        "modules": modules,
        "rule_modules": rule_modules,
        "config_literals": config_literals(),
        "cli": cli_table(),
        "yaml_resolvers": yaml_resolvers(),
    }
    json.dump(data, sys.stdout, indent=1, ensure_ascii=False, sort_keys=True)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
