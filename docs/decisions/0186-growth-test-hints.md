# ADR 0186 — Indirect Python test references in CI

## Decision

When a Python module contributes bytes outside the recognized test
import graph, a reviewer may need to find an existing subprocess test
or a test of the module's syntax. Neither pattern proves behavior.
Keep both out of import edges, test plans, execution and
[growth budgets](0185-ci-growth.md).

Enable the search with `--growth-test-hints` in a committed diff with
`--max-unreached-growth-bytes`. The Action accepts `growth-test-hints`
on PRs and skips the search on inventories. Remove the flag or turn off
the input to restore the previous output.

## Search

Use the reviewed head snapshot only. Select each `.py` entry with
positive `unreachedBytes` in growth report order, even within budget.
Reuse [embedded Python imports](0127-embedded-python.md) for subprocess
locations. Also inspect candidate Python test files for this pattern.

```python
def test_structure():
    import ast
    from pathlib import Path
    source = Path(__file__).resolve().parents[1] / "app" / "tools.py"
    tree = ast.parse(source.read_text())
```

Look in top-level undecorated `test_*` functions for the two local
imports, one literal path binding and a matching read in the following
expression, assertion or return. Resolve that path against known files
in memory. Report at most the first such binding per function. Aliases,
dynamic paths, shadowing, control flow and test discovery can all affect
what actually runs. No source, argument values or test names are needed
in the output beyond file paths and line numbers.

## Evidence

The private version 1 `growth-tests.json` includes `behavior` set to
`unverified`, `headCommit` and `growthSha256` over the exact bytes of
`growth.json`. The Action checks this binding, module order, counts
and locations before publication. Keep the existing fork and comment
permissions. Show at most five matching modules in the digest and
three in the optional PR comment.

Each entry in `modules` has a `file`, an `embedded` record with totals
and subprocess sites, and `inspectionCount` with `inspections` containing
`test`, `pathLine` and `parseLine`. Lines start at one. Keep up to 50
locations of each kind per module. Zero locations means the patterns
did not match. An empty module list means no eligible changes.

Return `modules: null` for incomplete growth evidence, failed searches
or excessive output. Bound the search to 10,000 targets and the file
to 2 MiB. Keep the raw review, SARIF, growth report and exit code
independent. Verify those artifacts with and without the flag on the
same commits, including an incomplete comparison. Exercise mismatched
reports and repeated publication against a simulated GitHub endpoint.
