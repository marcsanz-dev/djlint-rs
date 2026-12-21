"""Run djLint's own language server tests against djlint-rs.

    .venv-pure/Scripts/python tools/compare_server.py [pytest arguments]

djLint's tests/test_server.py drives `python -m djlint --lsp` over stdio, as
an editor does. Here that command starts djlint-rs instead. The tests whose
custom rules are Python modules are left out: djlint-rs cannot run those.
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
RUST = Path(os.environ.get("DJLINT_RS", ROOT / "target" / "release" / f"djlint-rs{EXE}")).resolve()

PYTHON_RULES = [
    "test_keeps_rule_modules_of_two_projects_apart",
    "test_exits_during_a_rule_that_never_ends",
    "test_keeps_the_protocol_from_a_rule_that_prints",
    "test_lives_through_a_rule_that_fails",
]


@pytest.fixture(autouse=True)
def _start_djlint_rs(monkeypatch: pytest.MonkeyPatch) -> None:
    """Swap the server that the tests start."""
    start = subprocess.Popen.__init__

    def init(self, args, *rest, **kwargs):  # noqa: ANN001, ANN002, ANN003, ANN202
        if list(args[:3]) != [sys.executable, "-m", "djlint"]:
            raise AssertionError(f"not the command djlint-rs stands in for: {args}")
        start(self, [str(RUST), *args[3:]], *rest, **kwargs)

    monkeypatch.setattr(subprocess.Popen, "__init__", init)


def main() -> int:
    if not RUST.is_file():
        sys.exit(f"{RUST} is missing: build it first")
    tests = ROOT / "reference" / "djLint" / "tests" / "test_server.py"
    left_out = " and ".join(f"not {name}" for name in PYTHON_RULES)
    # This file is the plugin, by name so that pytest-xdist's workers load it.
    arguments = [str(tests), "-q", "-p", "compare_server", "-p", "no:cacheprovider", "-k", left_out]
    return pytest.main([*arguments, *sys.argv[1:]])


if __name__ == "__main__":
    sys.exit(main())
