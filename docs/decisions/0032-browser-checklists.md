# 0032 · Run browser scenarios from acceptance checklists

Accepted

## Context

A correct price function can sit behind a broken form. An independent
reviewer should be able to check the displayed total on two screen sizes
without duplicating the steps or converting a product checklist by hand.

## Decision

Extend the [strict checklist](0011-acceptance-checklists.md) with a
`journey` fence below an item, after its optional function table. Compile
the literal lines into the same [browser contract](0006-browser-journeys.md)
as JSON. The CLI handles input files, validation and execution. This
dialect has no Markdown interpreter, step definitions, variables or
executable snippets.

- Trim each line and skip blank lines. Use three backticks with the
  lowercase name `journey` and an unlabelled three-backtick closing line.
  Give each scenario its own fence. Use the exact capitalization and
  spacing in the [example](../../fixtures/checklists/tickets.md).
- Start with `Given I open "page.html" on desktop`. The other endings
  are `on mobile` and `on desktop and mobile`.
- Optionally add `When I` and an action, then additional `And I` actions.
  Actions are `fill "id" with "value"`, `click "id"`, `wait for "id"` and
  `press "key"`. Use the same keys as a JSON journey.
- Require `Then "id" shows "text"` followed by zero or more
  `And "id" shows "text"` lines. Compare all assertions after the last
  action. Arguments are JSON strings. Reject trailing tokens, malformed
  strings, duplicate assertions and incomplete blocks.
- Append one journey per viewport after any existing journeys. Desktop
  runs first for a pair. Preserve every original check and validate the
  combined contract. Each journey needs a local HTML entry point, at
  most 16 actions and 1–8 assertions. The 16 KiB journey size and 32
  combined execution slot limits still apply. Reject Python contracts.

## Evidence and boundaries

Only an explicitly configured local runner can execute the site. Keep
expected text on the host. Draft JSON intentionally includes values.
Audit evidence records each scenario's Given line, one-based first journey,
viewports, action kinds and lines, assertion target IDs and lines in
`checklist.entries[].scenarios`. Omit that field for ordinary bullets.
As before, IDs, paths and local report titles are visible. A static
preview leaves every scenario unverified.

The offline report pairs results by that trace. If an action stops the
run, only completed actions receive credit. Remaining actions and
assertions show as unrun. Successful assertions alone cannot override
overflow, page errors, accessibility blockers or missing evidence.

The stdio server retains the operator-selected contract and checklist
paths. It checks ordered source lines, viewport pairing, contiguous
journey numbers, action counts, assertion IDs and consistency of observed
results. It binds browser outcomes to verified repair evidence. A changed
checklist invalidates the snapshot even if just a checkbox changed.
Neither an example nor a passing automated browser check establishes
complete product coverage or accessibility.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test scenarios` and
`make check-scenarios check-browser check-checklist check-repair check-mcp`.
Exercise the [ticket walkthrough](../../README.md#test-a-browser-flow-from-a-checklist).
Older CLIs reject the new syntax. To use one, convert the scenarios to
ordinary JSON journeys with `--draft --checklist`, review and merge them
into the external contract, then remove the corresponding fences. No
new dependencies, persisted data or runner protocol changes are needed.

## Label and role targets

[ADR 0033](0033-accessible-targets.md) extends both JSON and checklist
journeys with literal labels and roles. For these targets the runner
receives the selector, and reports use assertion numbers in place of IDs.

## Change assertions

[ADR 0034](0034-browser-transitions.md) adds an optional starting value
to a visible text assertion. It requires a separate control run per
viewport. Existing final text checks keep their original meaning.

[ADR 0035](0035-reload-checks.md) adds an optional exact field comparison
before and after one reload in the primary journey.
