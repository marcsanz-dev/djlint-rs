"""Replay recorded formatter stage calls through djlint-rs and compare.

    .venv-ref/Scripts/python -I tools/compare_stages.py STAGE [STAGE_DIR...] [--examples 3]

tools/format_stages.py records, for each stage of djLint's formatter, the
arguments of every call and what it returned (STAGE_DIR/<stage>.jsonl).
This script feeds those calls to `djlint-rs --debug-format-stage STAGE`,
which reads them as JSON lines on stdin and answers one JSON line each, and
compares the answers with djLint's.

With no STAGE_DIR it reads every folder under format-stages/. It prints each
mismatch with a short diff and exits with 1 if there is any.
"""

from __future__ import annotations

import argparse
import difflib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / f"djlint-rs{EXE}"))


def show(value: object) -> str:
    return value if isinstance(value, str) else json.dumps(value, ensure_ascii=False, indent=1)


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser()
    parser.add_argument("stage")
    parser.add_argument("dirs", nargs="*")
    parser.add_argument("--examples", type=int, default=3)
    options = parser.parse_args()

    dirs = [Path(d) for d in options.dirs] or sorted(p for p in (ROOT / "format-stages").iterdir() if p.is_dir())
    total = bad = 0
    elapsed = 0.0
    for folder in dirs:
        cases_file = folder / f"{options.stage}.jsonl"
        if not cases_file.is_file():
            continue
        # Not splitlines(): the documents hold U+2028 and other characters
        # it breaks on.
        lines = cases_file.read_text("utf-8").rstrip("\n").split("\n")
        started = time.perf_counter()
        proc = subprocess.run(
            [str(RUST), "--debug-format-stage", options.stage],
            input="\n".join(lines) + "\n",
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=3600,
        )
        elapsed += time.perf_counter() - started
        if proc.returncode != 0:
            print(f"djlint-rs failed on {cases_file} (exit {proc.returncode}):\n{proc.stderr[-2000:]}")
            return 1
        answers = proc.stdout.rstrip("\n").split("\n")
        if len(answers) != len(lines):
            print(f"{cases_file}: {len(lines)} cases but {len(answers)} answers")
            return 1
        shown = 0
        for number, (line, answer) in enumerate(zip(lines, answers), 1):
            case = json.loads(line)
            actual = json.loads(answer)
            total += 1
            if actual == case["output"]:
                continue
            bad += 1
            if shown < options.examples:
                shown += 1
                print(f"mismatch: {cases_file} case {number}, flags {' '.join(case['flags'])}")
                diff = difflib.unified_diff(
                    show(case["output"]).splitlines(),
                    show(actual).splitlines(),
                    "djLint",
                    "djlint-rs",
                    lineterm="",
                    n=1,
                )
                for diff_line in list(diff)[:30]:
                    print("    " + diff_line)
    print()
    print(f"{options.stage}: {total} calls, {total - bad} identical, {bad} differing ({elapsed:.2f}s)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
