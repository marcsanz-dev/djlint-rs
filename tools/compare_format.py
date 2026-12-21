"""Format the same templates with djLint and djlint-rs and compare the results.

    .venv-ref/Scripts/python -I tools/compare_format.py --suite format-tests
    .venv-ref/Scripts/python -I tools/compare_format.py corpus --profile django [--indent 2 ...]

Each tool reformats its own copy of the files in place (`--reformat`); the
script then compares every file byte for byte, and the exit codes. With
`--suite`, it reads a folder of groups, each a folder of .html files with an
args.json holding the `Config` keyword arguments djLint's test used (as
tools/make_corpus.py dumps them).

It prints each differing file with a short unified diff of the two outputs
and exits with 1 if any file differs. DJLINT_REF and DJLINT_RS override the
paths of the two binaries.
"""

from __future__ import annotations

import argparse
import difflib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from djlint_options import kwargs_to_flags  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
BIN = "Scripts" if sys.platform == "win32" else "bin"
DJLINT = Path(os.environ.get("DJLINT_REF", ROOT / ".venv-ref" / BIN / f"djlint{EXE}"))
RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / f"djlint-rs{EXE}"))


def reformat(binary: Path, folder: Path, flags: list[str]) -> tuple[int, float, str]:
    started = time.perf_counter()
    proc = subprocess.run(
        [str(binary), str(folder), "--reformat", "--quiet", *flags],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=600,
    )
    return proc.returncode, time.perf_counter() - started, proc.stderr


def compare_group(source: Path, flags: list[str], examples: int) -> tuple[int, int, float, float]:
    """Reformat copies of `source` with both tools; return (files, differing, t_py, t_rs)."""
    with tempfile.TemporaryDirectory() as tmp:
        py_dir = Path(tmp) / "djlint"
        rs_dir = Path(tmp) / "djlint-rs"
        shutil.copytree(source, py_dir, ignore=shutil.ignore_patterns("args.json"))
        shutil.copytree(source, rs_dir, ignore=shutil.ignore_patterns("args.json"))
        py_code, t_py, py_err = reformat(DJLINT, py_dir, flags)
        rs_code, t_rs, rs_err = reformat(RUST, rs_dir, flags)
        files = sorted(p.relative_to(py_dir) for p in py_dir.rglob("*") if p.is_file())
        differing = 0
        if py_code != rs_code:
            print(f"  exit code differs in {source} {flags}: djLint {py_code}, djlint-rs {rs_code}")
            if rs_err.strip():
                print("    djlint-rs stderr: " + rs_err.strip().splitlines()[-1])
        for rel in files:
            expected = (py_dir / rel).read_bytes()
            actual = (rs_dir / rel).read_bytes() if (rs_dir / rel).exists() else b""
            if expected == actual:
                continue
            differing += 1
            if differing <= examples:
                print(f"  differs: {source / rel} {' '.join(flags)}")
                diff = difflib.unified_diff(
                    expected.decode("utf-8", "replace").splitlines(),
                    actual.decode("utf-8", "replace").splitlines(),
                    "djLint",
                    "djlint-rs",
                    lineterm="",
                    n=1,
                )
                for line in list(diff)[:24]:
                    print("    " + line)
        return len(files), differing, t_py, t_rs


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser()
    parser.add_argument("paths", nargs="*")
    parser.add_argument("--suite", help="folder of option groups to run one by one")
    parser.add_argument("--examples", type=int, default=3, help="diffs to print per group")
    options, flags = parser.parse_known_args()

    runs: list[tuple[Path, list[str]]] = []
    if options.suite:
        for group in sorted(Path(options.suite).iterdir()):
            args_file = group / "args.json"
            if args_file.is_file():
                runs.append((group, kwargs_to_flags(json.loads(args_file.read_text("utf-8")))))
    else:
        runs = [(Path(p), flags) for p in options.paths]

    total = bad = 0
    t_py = t_rs = 0.0
    # Mostly many small groups, where starting the processes takes the time.
    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(lambda run: compare_group(*run, options.examples), runs))
    for files, differing, tp, tr in results:
        total += files
        bad += differing
        t_py += tp
        t_rs += tr

    print()
    print(f"files: {total}, identical {total - bad}, differing {bad}")
    print(f"time: djLint {t_py:.2f}s, djlint-rs {t_rs:.2f}s ({t_py / max(t_rs, 1e-9):.1f}x faster)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
