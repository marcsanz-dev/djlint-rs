"""Extract every case of the jsbeautifier and cssbeautifier test suites.

The generated suites (`jsbeautifier/tests/generated/tests.py` and
`cssbeautifier/tests/generated/tests.py`, about 21,000 lines) assert on
`beautify(input, options)` calls made through helpers that also rerun each
case on the expected output, with `\\r\\n` line endings, with the
beautifier disabled, wrapped in a block, and so on. Rather than parse the
assertions, this script runs both suites with `beautify` wrapped, and
records every call the suites make: the input, the options as a JSON map,
and what the Python package returned. The Rust port must return the same
for each (`cargo test beautify`).

    .venv-ref/Scripts/python.exe tools/beautify_cases.py [OUT]

OUT defaults to `data/beautify_cases.json`: `{"options": [map, ...],
"cases": [{"language", "input", "options": index, "output"}, ...]}`. The script exits with 1 if a
suite fails (the recording would then not be the suite's).
"""

from __future__ import annotations

import io
import json
import sys
import unittest
from pathlib import Path

import cssbeautifier
import jsbeautifier
from jsbeautifier.core.options import Options

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "data" / "beautify_cases.json"


def snapshot(options) -> dict | None:
    """The options as the JSON map the Rust port reads.

    An options object is read by attribute (`getattr`) exactly as a dict
    is read by key, so its attributes are the map; `raw_options` is the
    parsed copy of an earlier dict, not an option.
    """
    if options is None:
        return {}
    if isinstance(options, tuple):
        options = dict(options)
    if isinstance(options, dict):
        return dict(options)
    if isinstance(options, Options):
        return {
            key: value
            for key, value in vars(options).items()
            if key != "raw_options" and not key.startswith("_")
        }
    return None


def json_safe(value) -> bool:
    """Whether a value survives JSON (no lone surrogates)."""
    try:
        json.dumps(value, ensure_ascii=False).encode("utf-8")
    except (TypeError, UnicodeEncodeError):
        return False
    return True


def record(language: str, real_beautify, cases: list, seen: set, skipped: list):
    def wrapper(source, opts=None, *args):
        try:
            result = real_beautify(source, opts, *args)
            error = None
        except Exception as exc:  # noqa: BLE001 - recorded, then re-raised
            result = None
            error = f"{type(exc).__name__}: {exc}"
            raise
        finally:
            options = snapshot(opts)
            case = {"language": language, "input": source, "options": options}
            if error is None:
                case["output"] = result
            else:
                case["error"] = error
            if options is None or not json_safe(case):
                skipped.append(case.get("input"))
            else:
                key = json.dumps([language, source, options], sort_keys=True, ensure_ascii=False)
                if key not in seen:
                    seen.add(key)
                    cases.append(case)
        return result

    return wrapper


def run_suite(module_name: str) -> bool:
    suite = unittest.defaultTestLoader.loadTestsFromName(module_name)
    stream = io.StringIO()
    result = unittest.TextTestRunner(stream=stream, verbosity=0).run(suite)
    if not result.wasSuccessful():
        sys.stderr.write(stream.getvalue())
    return result.wasSuccessful()


def main() -> int:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_OUT
    cases: list = []
    seen: set = set()
    skipped: list = []

    real_js, real_css = jsbeautifier.beautify, cssbeautifier.beautify
    jsbeautifier.beautify = record("js", real_js, cases, seen, skipped)
    cssbeautifier.beautify = record("css", real_css, cases, seen, skipped)
    try:
        ok = run_suite("jsbeautifier.tests.generated.tests")
        ok = run_suite("cssbeautifier.tests.generated.tests") and ok
    finally:
        jsbeautifier.beautify, cssbeautifier.beautify = real_js, real_css

    # Most cases share one of a few hundred option maps: store each once.
    option_sets: list = []
    index: dict = {}
    compact = []
    for case in cases:
        key = json.dumps(case["options"], sort_keys=True)
        if key not in index:
            index[key] = len(option_sets)
            option_sets.append(case["options"])
        entry = {"language": case["language"], "input": case["input"], "options": index[key]}
        entry.update({k: case[k] for k in ("output", "error") if k in case})
        compact.append(entry)

    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        json.dumps({"options": option_sets, "cases": compact}, ensure_ascii=False, sort_keys=True)
        + "\n",
        encoding="utf-8",
        newline="\n",
    )
    counts = {lang: sum(c["language"] == lang for c in cases) for lang in ("js", "css")}
    print(
        f"wrote {len(cases)} cases ({counts['js']} js, {counts['css']} css) to {out}; "
        f"{len(skipped)} calls skipped (not representable as JSON)"
    )
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
