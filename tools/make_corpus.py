"""Build what the parity tools compare djlint-rs with.

    python tools/make_corpus.py

Makes, under the repository root (all gitignored):

- .venv-ref       the reference djLint, at the version of
                  data/djlint_patterns.json, as users install it;
- .venv-pure      the same version from source, uncompiled, so that its
                  functions can be wrapped (tools/format_stages.py);
- corpus/<pkg>    the .html templates of popular Django and Flask packages:
                  real templates, as they are;
- reference/      djLint's source;
- djlint-tests/<group>, format-tests/<group>
                  every document djLint's own test suite lints and formats,
                  grouped by the options the test used (args.json).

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
PYTHON = Path("Scripts/python.exe" if sys.platform == "win32" else "bin/python")

# Each package and the folder it installs. The versions are pinned so that a
# run today and one next year compare the same templates.
PACKAGES = {
    "django==6.1.4": "django",
    "wagtail==8.1.1": "wagtail",
    "django-allauth==65.23.2": "allauth",
    "django-debug-toolbar==9.0.0": "debug_toolbar",
    "crispy-bootstrap5==2026.9": "crispy_bootstrap5",
    "flask-admin==2.2.1": "flask_admin",
}


# The same for what the packages depend on: click words djLint's help and
# errors, and regex runs its patterns.
EXCLUDE_NEWER = "2026-12-21T00:00:00Z"


def run(*cmd: str | Path, **kwargs) -> None:
    print("+", " ".join(str(c) for c in cmd), flush=True)
    subprocess.run([str(c) for c in cmd], check=True, **kwargs)


def make_env(name: str, *packages: str | Path) -> Path:
    """A virtual environment with the packages; returns its interpreter."""
    env = ROOT / name
    if not env.exists():
        run("uv", "venv", env, "--python", "3.12", "-q")
    run("uv", "pip", "install", "--python", env / PYTHON, "--exclude-newer", EXCLUDE_NEWER, *packages, "-q")
    return env / PYTHON


def make_template_corpus() -> None:
    python = make_env(".venv-corpus", *PACKAGES)
    purelib = "import sysconfig; print(sysconfig.get_paths()['purelib'])"
    site = Path(subprocess.check_output([str(python), "-c", purelib], text=True).strip())
    for folder in PACKAGES.values():
        target = ROOT / "corpus" / folder
        shutil.rmtree(target, ignore_errors=True)
        for html in (site / folder).rglob("*.html"):
            copy = target / html.relative_to(site / folder)
            copy.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(html, copy)


def dump_test_inputs(python: Path, checkout: Path) -> None:
    """Run djLint's tests with a hook that writes down their documents."""
    conftest = checkout / "tests" / "conftest.py"
    run("git", "checkout", "-q", "--", "tests/conftest.py", cwd=checkout)
    hook = (ROOT / "tools" / "conftest_hook.py").read_text("utf-8")
    conftest.write_text(conftest.read_text("utf-8") + "\n\n" + hook, "utf-8")

    dumps = {"DJLINT_DUMP_DIR": "djlint-tests", "DJLINT_FORMAT_DUMP_DIR": "format-tests"}
    for folder in dumps.values():
        shutil.rmtree(ROOT / folder, ignore_errors=True)
    env = {**os.environ, **{name: str(ROOT / folder) for name, folder in dumps.items()}}
    # A test that fails does not matter here: only the documents are kept.
    command = [str(python), "-m", "pytest", "tests", "-q", "-n", "auto", "-p", "no:cacheprovider"]
    subprocess.run(command, cwd=checkout, env=env, check=False)

    for folder in dumps.values():
        groups = [p for p in (ROOT / folder).iterdir() if p.is_dir()]
        documents = sum(len(list(p.glob("*.html"))) for p in groups)
        print(f"{folder}: {documents} documents in {len(groups)} sets of options")
        if not documents:
            sys.exit(f"djLint's tests left no documents in {folder}")


def main() -> None:
    data = json.loads((ROOT / "data" / "djlint_patterns.json").read_text("utf-8"))
    version = data["djlint_version"]

    checkout = ROOT / "reference" / "djLint"
    if not checkout.exists():
        run("git", "clone", "--depth", "1", "--branch", f"v{version}",
            "https://github.com/djlint/djLint.git", checkout)  # fmt: skip
    make_env(".venv-ref", f"djlint=={version}")
    pure = make_env(".venv-pure", "-e", checkout, "pytest", "pytest-xdist", "typing_extensions")

    make_template_corpus()
    dump_test_inputs(pure, checkout)


if __name__ == "__main__":
    main()
