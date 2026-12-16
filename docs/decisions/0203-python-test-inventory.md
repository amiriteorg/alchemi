# 0203. Compare committed test filenames with one evidence source

## Problem

A clean selection can omit a whole test file. The report totals in
[0201](0201-test-actions.md) describe supplied reports only. A missing
report and a selection that returned no observations need different
follow-up.

## Inventory

`test-inventory --head REV` uses the committed
[test planning snapshot](0092-test-plan.md). The optional `--directory`
must name a visible relative directory containing a Python source.
Match whole directory components recursively. Include visible
`test*.py` and `*_test.py` filenames in UTF-8 byte order. Exclude hidden
components and the normal snapshot exclusions. A helper in a test
directory needs a matching name to count. Neither project configuration
nor imports influence discovery. A project can use different conventions
or contain examples, evaluation fixtures or inactive suites.

The v1 JSON identifies the resolved commit, snapshot, directory or null,
total and complete path list. Require a stable revision and the ordinary
snapshot limits. Reject more than 512 KiB of paths or a response over
1 MiB including the newline. Return exit 0 for a complete inventory
including an empty one, exit 2 without a partial list on errors.
Behavior remains unverified.

## Agent comparison

`alchemi_test_inventory` uses exactly one source per request.

- `operator` uses [independent reports](0141-operator-evidence.md),
  including any configured hourly scope.
- `scheduled` uses the inbox selection and approval checks. Preserve
  failures from replayed original assertions. A changed test or
  collection cannot earn a pass.
- `integration` uses the inbox integration plan and receipts. Withhold
  credit for a changed collection even if the new suite passed.

Revalidate the report source and Git snapshot on each page. For jobs,
require a matching fresh inbox and check the generation across the read.
Never substitute another source, run a test, approve a candidate or
infer a repair. Paths are untrusted metadata. The response exposes no
case names, test output, approval inputs or source strings.

Return the original selection status independently of the directory.
Partition candidate files into failed, incomplete, unverified, missing
and passed, in that order. Incomplete means no repeated observation.
Unverified includes skipped cases, insufficient counts and changed
collections. Missing means the chosen source contains no report for
this path. Count other reported paths separately. These are file
counts. Zero missing files gives no proof of runtime discovery, code
coverage or intended behavior.

Return up to 20 files with full totals per page. Bind each continuation
to the source, review time where available, inventory, validated evidence
and offset. Changing the directory, a passing report or the reviewed
snapshot invalidates earlier cursors. No existing command or report
requires migration.
