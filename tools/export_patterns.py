"""Export djLint's linter rules and every pattern its linter uses.

The Rust port embeds the JSON this writes, so the patterns are the exact
strings djLint compiles, not a hand copy that can drift. Besides the rules
of rules.yaml it writes:

- the engine's span patterns (ignored blocks, template blocks, pragmas),
- the patterns a Config builds, for each profile,
- every compiled pattern a rule module or helper module defines,
- the constants of const.py the rules read.

    .venv-ref/Scripts/python -I tools/export_patterns.py > data/djlint_patterns.json
"""

from __future__ import annotations

import importlib
import importlib.metadata
import json
import sys
import tempfile
from pathlib import Path

import regex
import yaml

import djlint
from djlint import const, helpers, settings
from djlint.lint import build_flags


def pattern(compiled) -> dict:
    return {"pattern": compiled.pattern, "flags": int(compiled.flags)}


def module_patterns(module) -> dict:
    """Every compiled regex a module defines at its top level."""
    return {
        name: pattern(value)
        for name, value in vars(module).items()
        if isinstance(value, regex.Pattern)
    }


def module_strings(module) -> dict:
    """Every top-level string or set of strings a module defines."""
    out = {}
    for name, value in vars(module).items():
        if not name.isupper() and not name.lstrip("_").isupper():
            continue
        if isinstance(value, str):
            out[name] = value
        elif isinstance(value, (frozenset, set, tuple, list)) and all(isinstance(x, str) for x in value):
            out[name] = sorted(value) if isinstance(value, (frozenset, set)) else list(value)
    return out


def main() -> None:
    rules_path = Path(djlint.__file__).parent / "rules.yaml"
    raw_rules = yaml.safe_load(rules_path.read_text(encoding="utf-8"))

    rules = []
    rule_modules = {}
    for entry in raw_rules:
        rule = entry["rule"]
        out = {
            "name": rule["name"],
            "message": rule["message"],
            "default": rule.get("default", True),
            "exclude": list(rule.get("exclude", [])),
            "skip_in_attributes": bool(rule.get("skip_in_attributes", False)),
        }
        if "python_module" in rule:
            out["python_module"] = rule["python_module"]
            module = importlib.import_module(rule["python_module"])
            rule_modules[rule["name"]] = {
                "patterns": module_patterns(module),
                "strings": module_strings(module),
            }
        if "patterns" in rule:
            out["flags"] = int(build_flags(rule.get("flags", "re.S")))
            out["patterns"] = list(rule["patterns"])
        rules.append(out)

    profiles = {}
    with tempfile.TemporaryDirectory() as tmp:
        for profile in sorted(settings._PROFILES):
            config = settings.Config(tmp, profile=profile, lint=True)
            profiles[profile] = {
                name: pattern(getattr(config, name))
                for name in (
                    "template_indent_ix_pattern",
                    "template_unindent_ix_pattern",
                    "tag_unindent_line_ix_pattern",
                    "attribute_pattern",
                )
            }

    data = {
        "djlint_version": importlib.metadata.version("djlint"),
        "rules": rules,
        "codes_excluded_by_profile": {
            k: list(v) for k, v in settings._CODES_EXCLUDED_BY_PROFILE.items()
        },
        "profiles": sorted(settings._PROFILES),
        "engine": {
            "lint_ignored_blocks": pattern(settings._LINT_IGNORED_BLOCKS_PATTERN),
            "lint_ignored_inline_blocks": pattern(settings._LINT_IGNORED_INLINE_BLOCKS_IX_PATTERN),
            "ignored_linter_blocks": pattern(settings._IGNORED_LINTER_BLOCKS_PATTERN),
            "template_blocks": pattern(settings._TEMPLATE_BLOCKS_PATTERN),
            "ignored_rules": [pattern(p) for p in settings._IGNORED_RULE_PATTERNS],
            "ignored_blocks": pattern(settings._IGNORED_BLOCKS_PATTERN),
            "ignored_inline_blocks": pattern(settings._IGNORED_INLINE_BLOCKS_IX_PATTERN),
            "unformatted_blocks": pattern(settings._UNFORMATTED_BLOCKS_PATTERN),
            "unformatted_blocks_coarse": pattern(settings._UNFORMATTED_BLOCKS_COARSE_PATTERN),
        },
        "profile_patterns": profiles,
        "helper_patterns": module_patterns(helpers),
        "rule_modules": rule_modules,
        "constants": module_strings(const),
    }
    json.dump(data, sys.stdout, indent=1, ensure_ascii=False, sort_keys=True)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
