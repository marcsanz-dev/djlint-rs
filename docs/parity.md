# How parity is checked

Speed matters only if the output stays the same. So every change to djlint-rs is
compared with djLint 1.54.11 itself, and CI fails on a single difference.

| What is compared | With | Differences |
|---|---|---:|
| Findings: file, start, end, rule and text | the 1,133 documents that djLint's tests lint, each with its test's options | 0 |
| | 869 templates of Django, Wagtail and four other projects, in several profiles | 0 |
| Formatted files, byte for byte | the 1,833 documents that djLint's tests format | 0 |
| | the same 869 templates | 0 |
| Output, exit code and files left behind | 302 command lines | 0, but for [some messages](switching.md#what-differs) |
| Language server | djLint's own server tests, run against djlint-rs | 0 |

Before the first release it was also tried on about 58,000 real templates of
some 400 projects, in ten template languages. None was formatted differently.
Later, every character of Unicode was tried in six places of a template, with the
same result.

That is evidence and not proof. If you find a template that the two tools treat
differently, [report it](https://github.com/marcsanz-dev/djlint-rs/issues): it is
the most useful thing you can send.

The README says
[how to run the comparisons yourself](https://github.com/marcsanz-dev/djlint-rs#checking-it-yourself),
on your own templates too.

## Speed

| `--profile django` | djLint 1.54.9 | djlint-rs | |
|---|---:|---:|---:|
| Lint 869 templates | 5.4 s | 0.20 s | **26x** |
| Check the formatting of 869 templates | 6.8 s | 0.26 s | **26x** |
| Lint 8,690 templates | 19.7 s | 1.8 s | **11x** |
| Check the formatting of 8,690 templates | 30.1 s | 2.2 s | **13x** |

Median wall time on Windows 11 with an Intel Core i7-12700KF. djLint, compiled
with mypyc as it comes from PyPI, spreads the files over worker processes. The
8,690 templates are ten copies of the 869. On a single thread djlint-rs is still
4 to 10 times faster.

## Why it is faster

- It starts at once: there is no interpreter to load, nor a worker process for
  each core.
- Threads share the compiled patterns, where each of djLint's processes compiles
  its own.
- The patterns are djLint's own, run by PCRE2, which turns them into machine
  code.
