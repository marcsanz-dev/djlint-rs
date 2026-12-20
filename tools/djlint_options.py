"""Turn the keyword arguments of djLint's `Config` into command-line flags.

djLint's test suite builds its configurations in Python, as
`Config(path, profile="django", indent=2)`. The comparison tools replay
those configurations through the command line of both tools, so they need
the equivalent flags.
"""

from __future__ import annotations

from typing import Any

# Keyword arguments that do not configure how a document is linted or
# formatted, or that the comparison tools set themselves.
NOT_OPTIONS = frozenset(
    {
        "check",
        "reformat",
        "lint",
        "stdin",
        "quiet",
        "python_rules",
        "configuration",
        "rules",
        "per_file_ignores",
        "linter_output_format",
        "github_output",
        "sarif",
        "statistics",
        "warn",
        "allow_empty_input",
        "on_warning",
        "stdin_filename",
        "prefer_configuration",
        "use_gitignore",
        "require_pragma",
        "exclude",
        "extend_exclude",
        "extension",
    }
)


def kwargs_to_flags(kwargs: dict[str, Any]) -> list[str]:
    """The flags that configure a run as `Config(**kwargs)` does.

    Arguments left at their default (None, False, empty) are skipped.
    """
    flags: list[str] = []
    for key in sorted(kwargs):
        value = kwargs[key]
        if key in NOT_OPTIONS or value is None or value is False or value in ("", [], ()):
            continue
        flag = "--" + key.replace("_", "-")
        if value is True:
            flags.append(flag)
        else:
            flags += [flag, str(value)]
    return flags
