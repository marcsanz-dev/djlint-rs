"""Run djLint and djlint-rs on the same files and compare what they report.

    .venv-ref/Scripts/python -I tools/compare.py [--profile django] [--include H017] PATH...
    .venv-ref/Scripts/python -I tools/compare.py --suite djlint-tests
    .venv-ref/Scripts/python -I tools/compare.py corpus --custom-blocks toc,card --custom-html mjml
    .venv-ref/Scripts/python -I tools/compare.py corpus --rules my_rules.yaml
    .venv-ref/Scripts/python -I tools/compare.py corpus --stdin --limit 100

Every finding is compared on its file, start, end, code and matched text.
The script prints, per rule, how many findings both tools agree on, how
many only djLint reports (missing) and how many only djlint-rs reports
(extra), with a few examples of each, and the time each tool took.

`--custom-blocks`, `--custom-html`, `--ignore-blocks` and `--rules` are
passed to both tools. `--stdin` feeds each file to both on stdin instead,
with `--stdin-filename` naming it (one run per file, so `--limit` keeps it
short).

`--suite` reads a folder of groups, each a folder of .html files with an
args.json holding the options to lint them with (the documents djLint's own
test suite lints, as tools/dump_djlint_tests.md describes).

It exits with 1 when the tools disagree. DJLINT_REF and DJLINT_RS override
the paths of the two binaries.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FORMAT = "{filename}\t{line}\t{end}\t{code}\t{match}"
if sys.platform == "win32":
    DJLINT = Path(os.environ.get("DJLINT_REF", ROOT / ".venv-ref" / "Scripts" / "djlint.exe"))
    RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / "djlint-rs.exe"))
else:
    DJLINT = Path(os.environ.get("DJLINT_REF", ROOT / ".venv-ref" / "bin" / "djlint"))
    RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / "djlint-rs"))


# djLint prints in the console's codepage unless told to use UTF-8.
ENV = {**os.environ, "PYTHONUTF8": "1"}
ENV.pop("GITHUB_ACTIONS", None)


def run(binary: Path, args: list[str], stdin: bytes | None = None) -> tuple[Counter, float]:
    cmd = [str(binary), *args, "--quiet", "--linter-output-format", FORMAT]
    started = time.perf_counter()
    try:
        proc = subprocess.run(
            cmd, capture_output=True, input=stdin, timeout=300, env=ENV, check=False
        )
    except subprocess.TimeoutExpired:
        sys.stderr.write(f"{binary.name} timed out on {args}\n")
        return Counter({("TIMEOUT", "", "", "TIMEOUT", " ".join(args)): 1}), 300.0
    elapsed = time.perf_counter() - started
    stdout = proc.stdout.decode("utf-8", errors="replace")
    if proc.returncode not in (0, 1):
        stderr = proc.stderr.decode("utf-8", errors="replace")
        sys.stderr.write(f"{binary.name} exited with {proc.returncode} on {args}:\n{stderr}\n")
        return Counter({("CRASH", "", "", "CRASH", " ".join(args)): 1}), elapsed
    findings: Counter = Counter()
    for line in stdout.splitlines():
        parts = line.split("\t")
        if len(parts) == 5:
            findings[tuple(parts)] += 1
    return findings, elapsed


def options_to_args(options: dict) -> list[str]:
    args: list[str] = []
    if "profile" in options:
        args += ["--profile", options["profile"]]
    if options.get("include"):
        args += ["--include", options["include"]]
    if options.get("ignore"):
        args += ["--ignore", options["ignore"]]
    if options.get("max_blank_lines"):
        args += ["--max-blank-lines", str(options["max_blank_lines"])]
    if options.get("preserve_blank_lines"):
        args += ["--preserve-blank-lines"]
    if options.get("quote_style"):
        args += ["--quote-style", options["quote_style"]]
    return args


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("paths", nargs="*")
    parser.add_argument("--suite", help="folder of option groups to run one by one")
    parser.add_argument("--profile")
    parser.add_argument("--include")
    parser.add_argument("--examples", type=int, default=3)
    parser.add_argument("--only", help="comma separated codes to report on")
    parser.add_argument("--custom-blocks")
    parser.add_argument("--custom-html")
    parser.add_argument("--ignore-blocks")
    parser.add_argument("--rules", help="a rules file in the .djlint_rules.yaml format")
    parser.add_argument("--stdin", action="store_true", help="feed each file on stdin")
    parser.add_argument("--extension", default="html", help="of the files --stdin feeds")
    parser.add_argument("--limit", type=int, help="feed at most this many files on stdin")
    options = parser.parse_args()

    extra: list[str] = []
    for flag in ("custom_blocks", "custom_html", "ignore_blocks", "rules"):
        if value := getattr(options, flag):
            extra += [f"--{flag.replace('_', '-')}", value]

    runs: list[tuple[list[str], bytes | None]] = []
    if options.suite:
        for group in sorted(Path(options.suite).iterdir()):
            args_file = group / "args.json"
            if args_file.is_file():
                group_args = options_to_args(json.loads(args_file.read_text("utf-8")))
                runs.append(([str(group), *group_args, *extra], None))
    else:
        common = list(extra)
        if options.profile:
            common += ["--profile", options.profile]
        if options.include:
            common += ["--include", options.include]
        if options.stdin:
            files: list[Path] = []
            for path in map(Path, options.paths):
                files += sorted(path.rglob(f"*.{options.extension}")) if path.is_dir() else [path]
            for file in files[: options.limit]:
                runs.append((["-", "--stdin-filename", str(file), *common], file.read_bytes()))
        else:
            runs.append(([*options.paths, *common], None))

    expected: Counter = Counter()
    actual: Counter = Counter()
    t_py = t_rs = 0.0
    # Mostly many small runs, where starting the processes takes the time.
    with ThreadPoolExecutor(8) as pool:
        results = pool.map(lambda r: (*run(DJLINT, *r), *run(RUST, *r)), runs)
    for e, tp, a, tr in results:
        expected += e
        actual += a
        t_py += tp
        t_rs += tr

    by_code: dict[str, dict[str, list]] = defaultdict(lambda: {"ok": [], "missing": [], "extra": []})
    for key in expected | actual:
        code = key[3]
        both = min(expected[key], actual[key])
        by_code[code]["ok"] += [key] * both
        by_code[code]["missing"] += [key] * (expected[key] - both)
        by_code[code]["extra"] += [key] * (actual[key] - both)

    only = set(options.only.split(",")) if options.only else None
    total_bad = 0
    print(f"{'code':6} {'agree':>7} {'missing':>8} {'extra':>6}")
    for code in sorted(by_code):
        if only and code not in only:
            continue
        r = by_code[code]
        bad = len(r["missing"]) + len(r["extra"])
        total_bad += bad
        flag = "" if bad == 0 else "  <--"
        print(f"{code:6} {len(r['ok']):7} {len(r['missing']):8} {len(r['extra']):6}{flag}")
    for code in sorted(by_code):
        if only and code not in only:
            continue
        r = by_code[code]
        for kind in ("missing", "extra"):
            for key in r[kind][: options.examples]:
                print(f"  {kind:7} {code} {key[0]}:{key[1]}-{key[2]} {key[4]!r}")

    agree = sum(len(r["ok"]) for r in by_code.values())
    print()
    print(f"findings: djLint {sum(expected.values())}, djlint-rs {sum(actual.values())}, agree {agree}")
    print(f"time: djLint {t_py:.2f}s, djlint-rs {t_rs:.2f}s ({t_py / max(t_rs, 1e-9):.1f}x faster)")
    return 1 if total_bad else 0


if __name__ == "__main__":
    sys.exit(main())
