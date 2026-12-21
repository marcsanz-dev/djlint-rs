"""Record the input and output of every stage of djLint's formatter.

    .venv-pure/Scripts/python -I tools/format_stages.py OUT_DIR --suite format-tests
    .venv-pure/Scripts/python -I tools/format_stages.py OUT_DIR corpus --flags "--profile django"

djLint's `formatter()` (djlint/reformat.py) is a pipeline of functions:
masking, entity formatting, compression, expansion, indentation,
condensing, restoring. This script runs the real pipeline on every document
with each of those functions wrapped, and writes what each one received and
returned to OUT_DIR/<stage>.jsonl, one JSON object per call:

    {"flags": [...], "args": [...], "kwargs": {...}, "output": ...}

`flags` are the command-line flags of the configuration, `args` the
positional arguments other than the configuration. The diff that --check
shows of each document is recorded as one more stage, `unified_diff`.
tools/compare_stages.py
replays these calls through djlint-rs, one stage at a time, so a stage can
be ported and checked before the stages around it exist.

It needs the pure-Python djLint of `.venv-pure` (an editable install of
reference/djLint): the compiled wheel calls its functions directly, past
any wrapper.
"""

from __future__ import annotations

import argparse
import dataclasses
import difflib
import hashlib
import json
import shlex
import sys
from collections import defaultdict
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
from djlint_options import NOT_OPTIONS, kwargs_to_flags  # noqa: E402

import djlint.formatter.condense as condense_module  # noqa: E402
import djlint.formatter.css as css_module  # noqa: E402
import djlint.formatter.indent as indent_module  # noqa: E402
import djlint.formatter.js as js_module  # noqa: E402
import djlint.reformat as reformat  # noqa: E402
from djlint.settings import Config  # noqa: E402

# The pipeline's functions, as reformat.py imports them, and the position of
# the Config among their arguments (None when they take none).
STAGES: dict[str, int | None] = {
    "mask_mako": None,
    "mask_unformatted_blocks": None,
    "format_entities": 1,
    "sort_load_tags": 1,
    "format_attribute_values": 1,
    "compress_html": 1,
    "encode_template_string_newlines": None,
    "expand_html": 1,
    "clean_whitespace": 1,
    "indent_html": 1,
    "condense_html": 1,
    "name_endblocks": 1,
    "restore_class_attribute_newlines": None,
    "restore_verbatim_attribute_newlines": None,
    "restore_unformatted_blocks": None,
    "restore_mako": None,
}
# Imported inside formatter() when the option is on.
LAZY_STAGES = {"format_css": css_module, "format_js": js_module}


def to_json(value: Any) -> Any:
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {f.name: to_json(getattr(value, f.name)) for f in dataclasses.fields(value)}
    if type(value).__name__ == "MaskedMako":
        return {name: getattr(value, name) for name in value.__slots__}
    if isinstance(value, (list, tuple)):
        return [to_json(v) for v in value]
    if isinstance(value, dict):
        return {str(k): to_json(v) for k, v in value.items()}
    return value


class Recorder:
    def __init__(self, out_dir: Path) -> None:
        self.out_dir = out_dir
        self.files: dict[str, Any] = {}
        self.seen: set[str] = set()
        self.counts: dict[str, int] = defaultdict(int)
        self.flags: list[str] = []

    def write(self, stage: str, args: list[Any], kwargs: dict[str, Any], output: Any) -> None:
        record = {
            "flags": self.flags,
            "args": to_json(args),
            "kwargs": to_json(kwargs),
            "output": to_json(output),
        }
        line = json.dumps(record, ensure_ascii=False)
        key = hashlib.sha1((stage + line).encode("utf-8", "surrogatepass")).hexdigest()
        if key in self.seen:
            return
        self.seen.add(key)
        if stage not in self.files:
            self.files[stage] = (self.out_dir / f"{stage}.jsonl").open("w", encoding="utf-8")
        self.files[stage].write(line + "\n")
        self.counts[stage] += 1

    def wrap(self, stage: str, function: Any, config_index: int | None) -> Any:
        def wrapper(*args: Any, **kwargs: Any) -> Any:
            output = function(*args, **kwargs)
            plain = [a for i, a in enumerate(args) if i != config_index]
            try:
                self.write(stage, plain, kwargs, output)
            except UnicodeEncodeError:
                pass  # a lone surrogate, which a Rust string cannot hold
            return output

        return wrapper

    def wrap_format_attributes(self, function: Any) -> Any:
        """`format_attributes`, which indenting and condensing call per tag.

        The tag is recorded as the offset it starts at, in characters.
        """

        def wrapper(config: Any, html: str, token: Any, before_tag: str) -> str:
            output = function(config, html, token, before_tag)
            if len(html) < 20_000:
                try:
                    self.write("format_attributes", [html, token.start, before_tag], {}, output)
                except UnicodeEncodeError:
                    pass
            return output

        return wrapper

    def close(self) -> None:
        for f in self.files.values():
            f.close()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("out_dir")
    parser.add_argument("paths", nargs="*")
    parser.add_argument("--suite")
    parser.add_argument("--flags", default="", help="Config options as flags, for PATHS")
    options = parser.parse_args()

    out_dir = Path(options.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    recorder = Recorder(out_dir)
    for stage, config_index in STAGES.items():
        setattr(reformat, stage, recorder.wrap(stage, getattr(reformat, stage), config_index))
    for stage, module in LAZY_STAGES.items():
        setattr(module, stage, recorder.wrap(stage, getattr(module, stage), 1))

    for module in (condense_module, indent_module):
        module.format_attributes = recorder.wrap_format_attributes(module.format_attributes)

    jobs: list[tuple[dict[str, Any], list[Path]]] = []
    if options.suite:
        for group in sorted(Path(options.suite).iterdir()):
            args_file = group / "args.json"
            if args_file.is_file():
                kwargs = json.loads(args_file.read_text("utf-8"))
                jobs.append((kwargs, sorted(group.glob("*.html"))))
    else:
        kwargs = flags_to_kwargs(shlex.split(options.flags))
        files = [f for p in options.paths for f in (Path(p).rglob("*.html") if Path(p).is_dir() else [Path(p)])]
        jobs.append((kwargs, sorted(files)))

    for kwargs, files in jobs:
        # Only what the flags reproduce, so both tools see the same options.
        allowed = {k: v for k, v in kwargs.items() if k not in NOT_OPTIONS}
        config = Config("dummy/source.html", **allowed)
        recorder.flags = kwargs_to_flags(kwargs)
        for path in files:
            source = path.read_text("utf-8")
            output = reformat.formatter(config, source)
            try:
                recorder.write("unified_diff", [source, output], {}, shown_diff(source, output))
            except UnicodeEncodeError:
                pass

    recorder.close()
    for stage in sorted(recorder.counts):
        print(f"{stage:40} {recorder.counts[stage]:6} calls")


def shown_diff(source: str, output: str) -> list[str]:
    """The diff djLint shows of a document: without the file name lines."""
    return list(difflib.unified_diff(source.splitlines(), output.splitlines()))[2:]


def flags_to_kwargs(flags: list[str]) -> dict[str, Any]:
    """The inverse of kwargs_to_flags, for flags given on this command line."""
    kwargs: dict[str, Any] = {}
    i = 0
    while i < len(flags):
        key = flags[i].removeprefix("--").replace("-", "_")
        if i + 1 < len(flags) and not flags[i + 1].startswith("--"):
            value: Any = flags[i + 1]
            if value.isdigit():
                value = int(value)
            kwargs[key] = value
            i += 2
        else:
            kwargs[key] = True
            i += 1
    return kwargs


if __name__ == "__main__":
    main()
