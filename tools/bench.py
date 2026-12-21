"""Time djLint and djlint-rs on the same templates.

    .venv-ref/Scripts/python -I tools/bench.py [--runs 5] PATH... [djLint options]

Each tool runs on the paths `--runs` times; the median wall time is reported,
for djlint-rs both with every core and with one thread (RAYON_NUM_THREADS=1),
so the gain from the language alone shows apart from the gain from
parallelism. djLint itself already spreads files over worker processes.
"""

from __future__ import annotations

import argparse
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
DJLINT = Path(os.environ.get("DJLINT_REF", ROOT / ".venv-ref" / ("Scripts" if EXE else "bin") / f"djlint{EXE}"))
RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / f"djlint-rs{EXE}"))


def time_runs(cmd: list[str], runs: int, env: dict | None = None) -> float:
    times = []
    for _ in range(runs):
        started = time.perf_counter()
        subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env, check=False)
        times.append(time.perf_counter() - started)
    return statistics.median(times)


def count_files(paths: list[str]) -> tuple[int, int]:
    files = size = 0
    for p in paths:
        path = Path(p)
        for f in [path] if path.is_file() else path.rglob("*.html"):
            files += 1
            size += f.stat().st_size
    return files, size


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("paths", nargs="+")
    parser.add_argument("--runs", type=int, default=5)
    options, flags = parser.parse_known_args()
    if "--reformat" in flags:
        parser.error("--reformat has nothing to do on the second run: use --check")

    args = [*options.paths, "--quiet", *flags]
    files, size = count_files(options.paths)
    print(f"{files} files, {size / 1e6:.1f} MB, median of {options.runs} runs")

    py = time_runs([str(DJLINT), *args], options.runs)
    rs = time_runs([str(RUST), *args], options.runs)
    rs1 = time_runs([str(RUST), *args], options.runs, env={**os.environ, "RAYON_NUM_THREADS": "1"})
    print(f"djLint                  {py:8.3f} s")
    print(f"djlint-rs (all cores)   {rs:8.3f} s   {py / rs:6.1f}x faster")
    print(f"djlint-rs (one thread)  {rs1:8.3f} s   {py / rs1:6.1f}x faster")


if __name__ == "__main__":
    main()
