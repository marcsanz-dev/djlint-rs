"""Build the corpora tools/compare.py checks parity on.

    python tools/make_corpus.py

Makes, under the repository root (all gitignored):

- .venv-ref       the reference djLint, pinned to the version in
                  data/djlint_patterns.json, with pytest to run its tests;
- corpus/<pkg>    the .html templates shipped by popular Django and Flask
                  packages: real templates, linted as they are;
- reference/      djLint's source at the same tag;
- corpus/djlint-tests/<group>
                  every document djLint's own test suite lints, grouped by
                  the options the test used (args.json in each group).

Needs uv and git on the PATH.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = "Scripts" if sys.platform == "win32" else "bin"
PACKAGES = [
    "django",
    "wagtail",
    "django-allauth",
    "django-debug-toolbar",
    "crispy-bootstrap5",
    "flask-admin",
]
TEMPLATE_FOLDERS = ["django", "wagtail", "allauth", "debug_toolbar", "crispy_bootstrap5", "flask_admin"]

DUMP_HOOK = '''

# --- djlint-rs: dump every linted document, for differential testing -------
import hashlib as _hashlib
import json as _json
import os as _os

_DUMP_DIR = _os.environ.get("DJLINT_DUMP_DIR")
_original_linter = linter


def linter(config, html, filename, filepath):  # type: ignore[no-redef]
    if _DUMP_DIR:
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
        args_json = _json.dumps(args, sort_keys=True)
        group = _hashlib.sha1(args_json.encode()).hexdigest()[:8]
        folder = _os.path.join(_DUMP_DIR, group)
        _os.makedirs(folder, exist_ok=True)
        with open(_os.path.join(folder, "args.json"), "w", encoding="utf-8") as f:
            f.write(args_json)
        key = _hashlib.sha1(html.encode("utf-8", "surrogatepass")).hexdigest()[:16]
        try:
            with open(_os.path.join(folder, f"{key}.html"), "w", encoding="utf-8", newline="") as f:
                f.write(html)
        except UnicodeEncodeError:
            pass
    return _original_linter(config, html, filename, filepath)
'''


def run(*cmd: str | Path, **kwargs) -> None:
    print("+", " ".join(str(c) for c in cmd), flush=True)
    subprocess.run([str(c) for c in cmd], check=True, **kwargs)


def main() -> None:
    data = json.loads((ROOT / "data" / "djlint_patterns.json").read_text("utf-8"))
    version = data["djlint_version"]

    ref = ROOT / ".venv-ref"
    if not ref.exists():
        run("uv", "venv", ref, "--python", "3.12", "-q")
    python = ref / BIN / ("python.exe" if sys.platform == "win32" else "python")
    run("uv", "pip", "install", "--python", python, f"djlint=={version}", "pytest", "pytest-xdist",
        "typing_extensions", "-q")

    corpus_env = ROOT / ".venv-corpus"
    if not corpus_env.exists():
        run("uv", "venv", corpus_env, "--python", "3.12", "-q")
    corpus_python = corpus_env / BIN / ("python.exe" if sys.platform == "win32" else "python")
    run("uv", "pip", "install", "--python", corpus_python, *PACKAGES, "-q")
    site = Path(subprocess.check_output(
        [str(corpus_python), "-c", "import sysconfig; print(sysconfig.get_paths()['purelib'])"], text=True
    ).strip())
    for folder in TEMPLATE_FOLDERS:
        source = site / folder
        target = ROOT / "corpus" / folder
        if target.exists():
            shutil.rmtree(target)
        for html in source.rglob("*.html"):
            dest = target / html.relative_to(source)
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(html, dest)

    checkout = ROOT / "reference" / "djLint"
    if not checkout.exists():
        run("git", "clone", "--depth", "1", "--branch", f"v{version}",
            "https://github.com/djlint/djLint.git", checkout)
    conftest = checkout / "tests" / "conftest.py"
    text = conftest.read_text("utf-8")
    if "djlint-rs: dump" not in text:
        conftest.write_text(text + DUMP_HOOK, "utf-8")

    dump = ROOT / "corpus" / "djlint-tests"
    if dump.exists():
        shutil.rmtree(dump)
    env = {**os.environ, "DJLINT_DUMP_DIR": str(dump)}
    # A test that fails does not matter here: only the documents are kept.
    subprocess.run([str(python), "-m", "pytest", "tests", "-q", "-p", "no:cacheprovider"],
                   cwd=checkout, env=env, check=False)
    groups = [p for p in dump.iterdir() if p.is_dir()]
    documents = sum(len(list(p.glob("*.html"))) for p in groups)
    print(f"corpus/djlint-tests: {documents} documents in {len(groups)} option groups")


if __name__ == "__main__":
    main()
