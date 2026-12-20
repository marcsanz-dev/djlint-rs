"""Compare the Rust beautifiers with jsbeautifier and cssbeautifier on real code.

    .venv-ref/Scripts/python.exe tools/compare_beautify.py [ROOT ...]
        [--report DIR] [--jobs N] [--max-size BYTES] [--quick]
    .venv-ref/Scripts/python.exe tools/compare_beautify.py --scaling

Collects javascript and css from ROOT folders (by default the corpus and
the corpus virtualenv's site-packages): every `.js` and `.css` file, the
bodies of the `<script>` and `<style>` elements of every `.html` file (raw,
and with template tags masked the way djLint masks them), and a set of
fragments of the shapes djLint feeds the beautifiers (empty, whitespace,
`<!-- -->` wrapped, JSON, packed and obfuscated code, CRLF line endings).

Each source is beautified under several option sets by the Python packages
(in parallel) and by the Rust port (through the ignored `batch` test of
`src/beautify/tests.rs`, in release mode), and the outputs are compared
byte for byte. A mismatch is written to the report folder as the input,
the options and both outputs. The script prints the matches per option
set and the time each side took, and exits with 1 if anything differs.

`--scaling` instead times both sides on growing inputs (a minified library
repeated 1, 4 and 16 times, and pathological shapes: deep nesting, long
strings, long lines) to show the time grows linearly with the size of the
input and output, and checks that the outputs still agree. Python is given up on after --timeout seconds a case.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import multiprocessing
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# The original checkout holds the corpus when this runs in a worktree.
MAIN = Path(os.environ.get("DJLINT_RS_MAIN", ROOT))
DEFAULT_ROOTS = [MAIN / "corpus", MAIN / ".venv-corpus" / "Lib" / "site-packages"]

JS_OPTION_SETS = {
    "default": {},
    "indent2": {"indent_size": 2},
    "tabs": {"indent_with_tabs": True},
    "wrap80": {"wrap_line_length": 80},
    "expand": {"brace_style": "expand"},
    "collapse,preserve-inline": {"brace_style": "collapse,preserve-inline"},
    "end-expand": {"brace_style": "end-expand"},
    "no-preserve-newlines": {"preserve_newlines": False},
    "end-with-newline": {"end_with_newline": True},
    "templating-django": {"templating": ["django"]},
    "templating-auto": {"templating": "auto"},
    "templating-all": {"templating": "django,erb,handlebars,php"},
    "djlint-level1": {"indent_level": 1},
    "djlint-level2-wrap": {"indent_level": 2, "wrap_line_length": 80, "indent_size": 2},
    "misc": {
        "keep_array_indentation": True,
        "space_in_paren": True,
        "jslint_happy": True,
        "break_chained_methods": True,
        "comma_first": True,
        "operator_position": "after-newline",
        "unescape_strings": True,
        "max_preserve_newlines": 2,
        "space_after_named_function": True,
    },
    "preserve-newline-ops": {"operator_position": "preserve-newline", "unindent_chained_methods": True},
    "e4x": {"e4x": True},
}

CSS_OPTION_SETS = {
    "default": {},
    "indent2": {"indent_size": 2},
    "tabs": {"indent_with_tabs": True},
    "wrap80": {"wrap_line_length": 80},
    "expand": {"brace_style": "expand"},
    "no-preserve-newlines": {"preserve_newlines": False},
    "end-with-newline": {"end_with_newline": True},
    "no-newline-between-rules": {"newline_between_rules": False},
    "no-selector-newline": {"selector_separator_newline": False},
    "space-around-combinator": {"space_around_combinator": True},
    "djlint-level1": {"indent_level": 1},
    "max-preserve-2": {"max_preserve_newlines": 2, "indent_empty_lines": True},
}

SCRIPT = re.compile(r"<script\b[^>]*>(.*?)</script\s*>", re.S | re.I)
STYLE = re.compile(r"<style\b[^>]*>(.*?)</style\s*>", re.S | re.I)
TEMPLATE_TAG = re.compile(r"\{%.*?%\}|\{\{.*?\}\}|\{#.*?#\}", re.S)

FRAGMENTS_JS = [
    "",
    " ",
    "\n\n",
    "\t \n  \r\n",
    "<!--\nvar a = 1;\n//-->",
    "<!--\nfunction f(){return 1}\n-->",
    "<!-- hide\ndocument.write('x')\n// -->",
    '{"a": [1, 2, {"b": null}], "c": "d", "e": true}',
    "[1,2,3,[4,5],{a:1}]",
    '{\n  "@context": "https://schema.org",\n  "@type": "Organization",\n  "name": "x"\n}',
    "var a=1;\r\nvar b=2;\r\nif(a){b()}\r\n",
    "#!/usr/bin/env node\nconsole.log(1)",
    "var x = `a ${b + `c ${d}`} e`;\nlet re = /[/]+\\//g, y = a / b / c;",
    "var _0x1234=[\"hello\",\"world\"];alert(_0x1234[0]+_0x1234[1]);",
    "javascript:alert(%22hello%20world%22)%3Bvoid(0)",
    "eval(function(p,a,c,k,e,d){e=function(c){return c};if(!''.replace(/^/,String)){while(c--){d[c]=k[c]||c}"
    "k=[function(e){return d[e]}];e=function(){return'\\\\w+'};c=1};while(c--){if(k[c]){p=p.replace(new RegExp("
    "'\\\\b'+e(c)+'\\\\b','g'),k[c])}}return p}('0 1=2;',3,3,'var|a|1'.split('|'),0,{}))",
    "var x = <div><span>{a}</span></div>;\nreturn <a href=\"b\"/>;",
    "/* beautify preserve:start */\nvar   a  =  1;\n/* beautify preserve:end */\nvar b=2;",
    "/* beautify ignore:start */\n var   a  =  1;\n/* beautify ignore:end */\nvar b=2;",
    "var ñandú = 'ü', \\u0061b = 1; π=3.14;",
    "a = '\\x41\\u0042\\u{43}\\xff';",
    "if (a) b(); else if (c) d(); else { e() }",
    "switch(a){case 1: b(); break; default: c()}",
    "async function* f(){ for await (const x of y) yield* x; }",
    "class A extends B { static #p = 1; get x(){return this.#p} set x(v){} }",
    "var a = {{ value|safe }};\nvar b = '{% url \"x\" %}';\n{% if a %}c();{% endif %}",
    "var a = /*__DJLINT_TEMPLATE_TAG_0__*/;\n/*__DJLINT_TEMPLATE_TAG_1__*/\nfoo(__DJLINT_TEMPLATE_TAG_2__);",
]

FRAGMENTS_CSS = [
    "",
    " ",
    "\n\n",
    "<!--\na { color: red }\n-->",
    "a{color:red;background:url(data:image/png;base64,AAA=)}",
    "@media (max-width:600px){a{color:red}.b:hover>c~d+e{x:y}}",
    "a{color:red}\r\nb{color:blue}\r\n",
    "$var: 1px;\n@mixin m($a, $b: 2) { width: $a; }\n.x { @include m(1px); &:hover { y: z } }",
    "@import url('x.css');@charset \"utf-8\";a{b:c!important}",
    ".grid{grid-template-areas:\n  'a b'\n  'c d';}",
    "a{/* c */b:c;// d\n}",
    "/* beautify ignore:start */\na  {  b : c }\n/* beautify ignore:end */\nd{e:f}",
    "a { color: {{ color }}; } {% if x %} b { c: d } {% endif %}",
    "a { color: __DJLINT_TEMPLATE_TAG_0__; }\n/*__DJLINT_TEMPLATE_TAG_1__*/\nb { c: d }",
    "@font-face{font-family:\"x\";src:url(x.woff2)format(\"woff2\")}",
    ".a::before{content:\"\\201C\"}.b\\:c{d:e}",
]


def mask(source: str) -> str:
    """Template tags replaced with markers, as djLint's mask_template_tags does."""
    count = 0

    def replace(match: re.Match[str]) -> str:
        nonlocal count
        marker = f"__DJLINT_TEMPLATE_TAG_{count}__"
        count += 1
        line_start = source.rfind("\n", 0, match.start()) + 1
        line_end = source.find("\n", match.end())
        line_end = len(source) if line_end < 0 else line_end
        if not source[line_start : match.start()].strip() and not source[match.end() : line_end].strip():
            return f"/*{marker}*/"
        return marker

    return TEMPLATE_TAG.sub(replace, source)


def collect(roots: list[Path], max_size: int) -> list[tuple[str, str, str]]:
    """(name, language, source) for every distinct source found."""
    sources: list[tuple[str, str, str]] = []
    seen: set[tuple[str, str]] = set()

    def add(name: str, language: str, text: str) -> None:
        key = (language, hashlib.sha1(text.encode("utf-8", "surrogatepass")).hexdigest())
        if key not in seen:
            seen.add(key)
            sources.append((name, language, text))

    for i, text in enumerate(FRAGMENTS_JS):
        add(f"<fragment js {i}>", "js", text)
    for i, text in enumerate(FRAGMENTS_CSS):
        add(f"<fragment css {i}>", "css", text)

    for root in roots:
        if not root.exists():
            print(f"skipping missing {root}", file=sys.stderr)
            continue
        for path in sorted(root.rglob("*")):
            suffix = path.suffix.lower()
            if suffix not in {".js", ".css", ".html", ".htm"} or not path.is_file():
                continue
            if path.stat().st_size > max_size:
                continue
            try:
                text = path.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            name = str(path.relative_to(root.parent)) if root.parent in path.parents else str(path)
            if suffix == ".js":
                add(name, "js", text)
            elif suffix == ".css":
                add(name, "css", text)
            else:
                for pattern, language in ((SCRIPT, "js"), (STYLE, "css")):
                    for n, match in enumerate(pattern.finditer(text)):
                        body = match.group(1)
                        if not body.strip():
                            continue
                        add(f"{name} <{language} {n}>", language, body)
                        if TEMPLATE_TAG.search(body):
                            add(f"{name} <{language} {n} masked>", language, mask(body))
    return sources


# ---- Python side ----

_SOURCES: list[str] = []


def _init_worker(sources: list[str]) -> None:
    global _SOURCES
    _SOURCES = sources


def _run_python(task: tuple[int, str, int, dict]) -> tuple[int, dict]:
    import cssbeautifier
    import jsbeautifier

    index, language, source_index, options = task
    beautify = jsbeautifier.beautify if language == "js" else cssbeautifier.beautify
    start = time.perf_counter()
    try:
        output = beautify(_SOURCES[source_index], dict(options))
        # A lone surrogate (from `unescape_strings` on `\\ud800`) cannot be
        # written as UTF-8; djLint prints it with backslashreplace, as the
        # Rust port writes it.
        output = output.encode("utf-8", "backslashreplace").decode("utf-8")
        result = {"output": output}
    except Exception as exc:  # noqa: BLE001 - reported as a result
        result = {"error": f"{type(exc).__name__}: {exc}"}
    result["seconds"] = time.perf_counter() - start
    return index, result


def run_python(sources: list[str], cases: list[tuple[str, int, int]], option_sets: list[dict], jobs: int):
    tasks = [(i, lang, src, option_sets[opt]) for i, (lang, src, opt) in enumerate(cases)]
    # The largest sources first, so no worker is left with one at the end.
    tasks.sort(key=lambda t: -len(sources[t[2]]))
    results: list = [None] * len(tasks)
    with multiprocessing.Pool(jobs, initializer=_init_worker, initargs=(sources,)) as pool:
        for index, result in pool.imap_unordered(_run_python, tasks, chunksize=4):
            results[index] = result
    return results


# ---- Rust side ----


def run_rust(sources: list[str], cases: list[tuple[str, int, int]], option_sets: list[dict]):
    with tempfile.TemporaryDirectory() as tmp:
        batch_in = Path(tmp) / "in.json"
        batch_out = Path(tmp) / "out.json"
        batch_in.write_text(
            json.dumps({"sources": sources, "options": option_sets, "cases": cases}, ensure_ascii=False),
            encoding="utf-8",
        )
        env = dict(os.environ, BEAUTIFY_BATCH_IN=str(batch_in), BEAUTIFY_BATCH_OUT=str(batch_out))
        command = ["cargo", "test", "--release", "--quiet", "beautify::tests::batch", "--", "--ignored", "--exact"]
        subprocess.run(command, cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL)
        return json.loads(batch_out.read_text(encoding="utf-8"))


def first_difference(a: str, b: str) -> str:
    al, bl = a.split("\n"), b.split("\n")
    for i in range(max(len(al), len(bl))):
        x = al[i] if i < len(al) else "<none>"
        y = bl[i] if i < len(bl) else "<none>"
        if x != y:
            return f"line {i + 1}: python {x[:100]!r} / rust {y[:100]!r}"
    return "(identical lines)"


def scaling_inputs() -> list[tuple[str, str, str]]:
    """(name, language, source) of growing and pathological inputs."""
    site = MAIN / ".venv-corpus" / "Lib" / "site-packages"
    jquery = (site / "django/contrib/admin/static/admin/js/vendor/jquery/jquery.min.js").read_text(encoding="utf-8")
    css = (site / "wagtail/admin/static/wagtailadmin/css/core.css").read_text(encoding="utf-8")
    css_min = re.sub(r"\s+", " ", css)
    inputs = []
    for times in (1, 4, 12):
        inputs.append((f"jquery.min.js x{times}", "js", "\n".join([jquery] * times)))
    for times in (1, 4):
        inputs.append((f"core.css minified x{times}", "css", "".join([css_min] * times)))
    for n in (8_000, 32_000, 128_000):
        inputs.append((f"string {n * 6}", "js", "var s = '" + "x" * (n * 6) + "';"))
        inputs.append((f"one line of {n} statements", "js", "a=b+c;" * n))
        inputs.append((f"{n} lines", "js", "foo(bar, baz);\n" * n))
        inputs.append((f"css {n} rules", "css", "a>b:hover{color:red;margin:0 auto}" * n))
        inputs.append((f"nested calls {n // 4}", "js", "f(" * (n // 4) + ")" * (n // 4)))
    # Every level of a nested block is indented one step more, so the
    # output of these grows with the square of the depth, on both sides.
    for n in (1_000, 2_000, 4_000):
        inputs.append((f"nested arrays {n}", "js", "[" * n + "]" * n))
        inputs.append((f"nested objects {n}", "js", "{a:" * n + "1" + "}" * n))
        inputs.append((f"nested blocks {n}", "js", "if(a){" * n + "}" * n))
        inputs.append((f"css nested {n}", "css", "a{" * n + "}" * n))
    return inputs


_ONE_CASE = """
import json, sys, time
import cssbeautifier, jsbeautifier
language, path, options = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
source = open(path, encoding="utf-8").read()
beautify = jsbeautifier.beautify if language == "js" else cssbeautifier.beautify
sys.setrecursionlimit(1_000_000)
start = time.perf_counter()
try:
    out = {"output": beautify(source, options).encode("utf-8", "backslashreplace").decode("utf-8")}
except Exception as exc:
    out = {"error": f"{type(exc).__name__}: {exc}"}
out["seconds"] = time.perf_counter() - start
sys.stdout.buffer.write(json.dumps(out).encode("utf-8"))
"""


def run_scaling(jobs: int, timeout: float) -> int:
    """Times both sides on growing inputs; Python runs each case in a
    process of its own, given up after `timeout` seconds."""
    from concurrent.futures import ThreadPoolExecutor

    found = scaling_inputs()
    sources = [text for _, _, text in found]
    option_sets = [{}, {"brace_style": "collapse,preserve-inline", "wrap_line_length": 80}]
    cases = [(lang, s, 0) for s, (_, lang, _) in enumerate(found)]
    cases += [(lang, s, 1) for s, (_, lang, _) in enumerate(found) if lang == "js"]

    with tempfile.TemporaryDirectory() as tmp:
        paths = []
        for s, text in enumerate(sources):
            path = Path(tmp) / f"{s}.txt"
            path.write_text(text, encoding="utf-8")
            paths.append(path)

        def python_case(case):
            language, s, o = case
            command = [sys.executable, "-I", "-c", _ONE_CASE, language, str(paths[s]), json.dumps(option_sets[o])]
            try:
                done = subprocess.run(command, capture_output=True, timeout=timeout, check=True)
                return json.loads(done.stdout)
            except subprocess.TimeoutExpired:
                return {"timeout": True, "seconds": timeout}
            except subprocess.CalledProcessError as exc:
                return {"crash": exc.stderr.decode("utf-8", "replace")[-200:], "seconds": 0.0}

        with ThreadPoolExecutor(jobs) as pool:
            py = list(pool.map(python_case, cases))
    rs = run_rust(sources, cases, option_sets)

    failed = 0
    for i, (language, s, o) in enumerate(cases):
        if "timeout" in py[i] or "crash" in py[i]:
            verdict = f"python {'timed out' if 'timeout' in py[i] else 'crashed'}"
            py_time = f">{timeout:.0f}s" if "timeout" in py[i] else "crash"
        else:
            same = py[i].get("output") == rs[i].get("output") and ("error" in py[i]) == ("error" in rs[i])
            failed += not same
            verdict = "same" if same else "DIFFERENT"
            py_time = f"{py[i]['seconds']:.2f}s"
        print(
            f"{found[s][0]:<30} {'preserve-inline,wrap80' if o else 'defaults':<22} "
            f"{len(sources[s]) / 1e3:>7.0f}k -> {len(rs[i].get('output', '')) / 1e3:>7.0f}k chars  "
            f"python {py_time:>8}  "
            f"rust {rs[i]['seconds']:>6.3f}s  {verdict}"
        )
    return 1 if failed else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("roots", nargs="*", type=Path, default=DEFAULT_ROOTS)
    parser.add_argument("--report", type=Path, default=ROOT / "scratch" / "beautify-mismatches")
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) - 1))
    parser.add_argument("--max-size", type=int, default=2_000_000, help="skip larger files")
    parser.add_argument("--quick", action="store_true", help="default options only")
    parser.add_argument("--scaling", action="store_true", help="time growing inputs instead")
    parser.add_argument("--timeout", type=float, default=120, help="python's time per scaling case")
    args = parser.parse_args()
    if args.scaling:
        return run_scaling(args.jobs, args.timeout)

    found = collect(args.roots, args.max_size)
    js_sets = {"default": {}} if args.quick else JS_OPTION_SETS
    css_sets = {"default": {}} if args.quick else CSS_OPTION_SETS
    option_names = [f"js:{n}" for n in js_sets] + [f"css:{n}" for n in css_sets]
    option_sets = list(js_sets.values()) + list(css_sets.values())

    sources = [text for _, _, text in found]
    cases: list[tuple[str, int, int]] = []
    for s, (_, language, _) in enumerate(found):
        for o, name in enumerate(option_names):
            if name.startswith(language + ":"):
                cases.append((language, s, o))

    n_js = sum(lang == "js" for _, lang, _ in found)
    n_css = len(found) - n_js
    size = sum(len(t) for t in sources)
    print(f"{len(found)} sources ({n_js} js, {n_css} css, {size / 1e6:.1f} M chars), {len(cases)} cases")

    start = time.perf_counter()
    py_results = run_python(sources, cases, option_sets, args.jobs)
    py_wall = time.perf_counter() - start
    start = time.perf_counter()
    rs_results = run_rust(sources, cases, option_sets)
    rs_wall = time.perf_counter() - start

    per_set: dict[str, list[int]] = {name: [0, 0] for name in option_names}
    mismatches = []
    for i, (language, s, o) in enumerate(cases):
        py, rs = py_results[i], rs_results[i]
        stats = per_set[option_names[o]]
        stats[1] += 1
        same = py.get("output") == rs.get("output") and ("error" in py) == ("error" in rs)
        if same:
            stats[0] += 1
        else:
            mismatches.append((i, language, s, o, py, rs))

    width = max(len(n) for n in option_names)
    for name in option_names:
        ok, total = per_set[name]
        print(f"  {name:<{width}}  {ok:>6}/{total:<6} {'ok' if ok == total else 'MISMATCH'}")

    py_cpu = sum(r["seconds"] for r in py_results)
    rs_cpu = sum(r["seconds"] for r in rs_results)
    print(f"python: {py_cpu:.1f}s of beautifying ({py_wall:.1f}s wall on {args.jobs} processes)")
    print(f"rust:   {rs_cpu:.1f}s of beautifying ({rs_wall:.1f}s wall with the build, one thread)")
    slowest = sorted(range(len(cases)), key=lambda i: -py_results[i]["seconds"])[:5]
    for i in slowest:
        language, s, o = cases[i]
        print(
            f"  {found[s][0]} [{option_names[o]}] ({len(sources[s]) / 1e3:.0f}k chars): "
            f"python {py_results[i]['seconds']:.2f}s, rust {rs_results[i]['seconds']:.3f}s"
        )

    if mismatches:
        args.report.mkdir(parents=True, exist_ok=True)
        for n, (i, language, s, o, py, rs) in enumerate(mismatches):
            folder = args.report / f"{n:04d}_{language}"
            folder.mkdir(exist_ok=True)
            (folder / "input.txt").write_text(sources[s], encoding="utf-8", errors="surrogatepass")
            (folder / "case.json").write_text(
                json.dumps({"name": found[s][0], "options": option_sets[o], "set": option_names[o]}, indent=2),
                encoding="utf-8",
            )
            for side, result in (("python", py), ("rust", rs)):
                text = result.get("output", f"<error> {result.get('error')}")
                (folder / f"{side}.txt").write_text(text, encoding="utf-8", errors="surrogatepass")
            if n < 20:
                detail = first_difference(py.get("output", str(py.get("error"))), rs.get("output", str(rs.get("error"))))
                print(f"MISMATCH {found[s][0]} [{option_names[o]}]: {detail}")
        print(f"{len(mismatches)} mismatches written to {args.report}")
        return 1
    print("all outputs identical")
    return 0


if __name__ == "__main__":
    sys.exit(main())
