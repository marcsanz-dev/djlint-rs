"""Write LICENSE-THIRD-PARTY: the licenses of what djlint-rs contains.

    python tools/third_party_licenses.py [--check]

That is the Python code it ports besides djLint's own, read from .venv-pure
(tools/make_corpus.py makes it), and the crates and C libraries compiled
into the binary, read from cargo's registry. Run it after changing a
dependency. `--check` writes nothing and exits with 1 if the file no longer
lists every crate.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "LICENSE-THIRD-PARTY"
RULE = "=" * 80

# A crate's license files, best first: every crate offered under a choice of
# licenses is used here under the MIT license, where it is one of them.
LICENSE_FILES = ["license-mit", "license.txt", "license", "license-apache"]


def compiled_crates() -> list[dict]:
    """The crates in the binary on any platform, without build tools."""
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "--edges", "normal,no-proc-macro", "--target", "all",
         "--prefix", "none", "--format", "{p}"],
        cwd=ROOT, text=True, encoding="utf-8",
    )  # fmt: skip
    names = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT, encoding="utf-8"
    )
    crates = [
        package
        for package in json.loads(metadata)["packages"]
        if (package["name"], f"v{package['version']}") in names and package["name"] != "djlint-rs"
    ]
    return sorted(crates, key=lambda package: (package["name"], package["version"]))


def license_text(folder: Path) -> str:
    files = {path.name.lower(): path for path in folder.iterdir() if path.is_file()}
    for name in LICENSE_FILES:
        if name in files:
            return files[name].read_text("utf-8")
    return ""


def comment_text(source: str, first: str, last: str) -> str:
    """The lines of a comment from one holding `first` to one holding `last`."""
    lines = [re.sub(r"^# ?", "", line) for line in source.splitlines()]
    start = next(i for i, line in enumerate(lines) if first in line)
    end = next(i for i in range(start, len(lines)) if last in lines[i])
    return "\n".join(lines[start : end + 1])


def ported_python() -> list[tuple[str, str]]:
    env = ROOT / ".venv-pure"
    python = env / ("Scripts/python.exe" if sys.platform == "win32" else "bin/python")
    code = "import json, sys, sysconfig; print(json.dumps([sys.base_prefix, sysconfig.get_paths()['stdlib'], sysconfig.get_paths()['purelib']]))"
    base, stdlib, purelib = map(Path, json.loads(subprocess.check_output([str(python), "-I", "-c", code])))
    cpython = next(p for p in (base / "LICENSE.txt", stdlib / "LICENSE.txt") if p.is_file())
    beautifier = (purelib / "jsbeautifier" / "__init__.py").read_text("utf-8")
    json5 = next(purelib.glob("json5-*.dist-info/licenses/LICENSE")).read_text("utf-8")
    return [
        (
            "js-beautify (jsbeautifier, cssbeautifier), ported in src/beautify/",
            comment_text(beautifier, "The MIT License", "SOFTWARE."),
        ),
        ("pyjson5, ported in src/format/json5.rs", json5),
        (
            "CPython, parts of whose standard library are ported (difflib, json, ast,\n"
            "tokenize, html and str.format, in the src/ modules that say so)",
            cpython.read_text("utf-8").split("\nAdditional Conditions for this Windows binary build")[0],
        ),
    ]


def main() -> int:
    crates = compiled_crates()
    if "--check" in sys.argv[1:]:
        listed = OUTPUT.read_text("utf-8")
        missing = [f"{c['name']} {c['version']}" for c in crates if f"{c['name']} {c['version']}\n" not in listed]
        for crate in missing:
            print(f"{OUTPUT.name} does not list {crate}: run tools/third_party_licenses.py")
        return 1 if missing else 0

    sections = ported_python()
    registry = {crate["name"]: Path(crate["manifest_path"]).parent for crate in crates}
    pcre2 = (registry["pcre2-sys"] / "upstream" / "src" / "pcre2_compile.c").read_text("utf-8")
    sections.append(
        ("PCRE2, compiled into the binary by pcre2-sys", pcre2[pcre2.index("/* PCRE is") + 3 : pcre2.index("*/", 400)])
    )
    mimalloc = registry["libmimalloc-sys"] / "c_src" / "mimalloc"
    library = next(path for path in sorted(mimalloc.glob("**/LICENSE")))
    sections.append(("mimalloc, compiled into the binary by libmimalloc-sys", library.read_text("utf-8")))

    # Many crates share one text word for word.
    by_text: dict[str, list[str]] = {}
    for crate in crates:
        text = license_text(Path(crate["manifest_path"]).parent)
        text = text or f"Licensed under {crate['license']}; see {crate['repository']}."
        by_text.setdefault(text.replace("\r\n", "\n").strip(), []).append(f"{crate['name']} {crate['version']}")
    sections += [("Rust crates compiled into the binary:\n\n" + "\n".join(names), text) for text, names in by_text.items()]

    head = (
        "Licenses of the third-party software in djlint-rs.\n\n"
        "djlint-rs itself is a port of djLint and has its license, the GPL version 3 or\n"
        "later (see LICENSE). It also holds ports of, or is compiled with, the software\n"
        "below. Written by tools/third_party_licenses.py.\n"
    )
    parts = [head]
    for title, text in sections:
        text = "\n".join(line.rstrip() for line in text.replace("\r\n", "\n").strip().splitlines())
        parts.append(f"{RULE}\n{title}\n{RULE}\n\n{text}\n")
    OUTPUT.write_text("\n".join(parts), "utf-8", newline="\n")
    print(f"{OUTPUT.name}: {len(sections)} licenses, {len(crates)} crates")
    return 0


if __name__ == "__main__":
    sys.exit(main())
