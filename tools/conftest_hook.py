"""Dump the documents djLint's own tests lint and format.

tools/make_corpus.py appends this file to djLint's tests/conftest.py. With
DJLINT_DUMP_DIR or DJLINT_FORMAT_DUMP_DIR set, every document a test lints
or formats is written there, in one folder per set of options, whose
args.json holds them.
"""
# ruff: noqa

import hashlib as _hashlib
import json as _json
import os as _os

import djlint.reformat as _reformat
import djlint.settings as _settings


def _dump(root, args_json, source):
    group = _hashlib.sha1(args_json.encode()).hexdigest()[:8]
    folder = _os.path.join(root, group)
    _os.makedirs(folder, exist_ok=True)
    with open(_os.path.join(folder, "args.json"), "w", encoding="utf-8") as f:
        f.write(args_json)
    key = _hashlib.sha1(source.encode("utf-8", "surrogatepass")).hexdigest()[:16]
    try:
        with open(_os.path.join(folder, f"{key}.html"), "w", encoding="utf-8", newline="") as f:
            f.write(source)
    except UnicodeEncodeError:
        pass  # a lone surrogate, which no file can hold


_LINT_DUMP_DIR = _os.environ.get("DJLINT_DUMP_DIR")
if _LINT_DUMP_DIR:
    _original_linter = linter

    def linter(config, html, filename, filepath):  # type: ignore[no-redef]
        args = {}
        if config.has_profile:
            args["profile"] = config.profile
        if config.include:
            args["include"] = config.include
        if config.ignore:
            args["ignore"] = config.ignore
        if config.max_blank_lines:
            args["max_blank_lines"] = config.max_blank_lines
        if config.preserve_blank_lines:
            args["preserve_blank_lines"] = True
        if config.quote_style != "double":
            args["quote_style"] = config.quote_style
        _dump(_LINT_DUMP_DIR, _json.dumps(args, sort_keys=True), html)
        return _original_linter(config, html, filename, filepath)


_FORMAT_DUMP_DIR = _os.environ.get("DJLINT_FORMAT_DUMP_DIR")
if _FORMAT_DUMP_DIR:

    class _RecordingConfig(_settings.Config):
        """A Config that remembers the options it was built with."""

        def __init__(self, src, **kwargs):
            super().__init__(src, **kwargs)
            self._options = {
                k: (str(v) if isinstance(v, _os.PathLike) else v) for k, v in kwargs.items()
            }

    _settings.Config = _RecordingConfig
    Config = _RecordingConfig  # the fixtures above build Config
    _original_formatter = _reformat.formatter

    def _recording_formatter(config, rawcode):
        result = _original_formatter(config, rawcode)
        options = getattr(config, "_options", None)
        if options is not None:
            try:
                args_json = _json.dumps(options, sort_keys=True)
            except TypeError:
                return result
            _dump(_FORMAT_DUMP_DIR, args_json, rawcode)
        return result

    _reformat.formatter = _recording_formatter
