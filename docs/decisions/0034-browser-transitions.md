# 0034 · Check a visible change with and without the triggering action

Accepted

## Context

The [draft editor](../../fixtures/save-draft) shows a saved indicator
before the user clicks its inert button. A final text assertion passes.
Even a separate starting check can miss a timer that changes the text
independently of the click.

## Decision

Add optional `from` to a v1 browser assertion. In a
[checklist](0032-browser-checklists.md) use
`Then status "Draft state" changes from "Unsaved" to "Saved"`.
All existing [target types](0033-accessible-targets.md) work. An ordinary
`shows` assertion still checks only the final state. A change assertion
requires nonempty, distinct starting and final text after whitespace
normalization, each at most 2,048 UTF-8 bytes. Reject explicit nulls.
A draft includes both values. Neither is included in runner requests or
evidence. The existing visibility, uniqueness and hit testing rules apply.

Use the final click, fill or keyboard press in the journey as the trigger.
Reject changes without one. Any following actions must be waits. Each
viewport with at least one change assertion consumes two execution slots.
Multiple changes in one journey share the action and the control.

1. In the [isolated browser](0006-browser-journeys.md), run the setup.
   Read each change target immediately before the trigger. The host checks
   that each visible value matches its required starting text.
2. Execute the action and any trailing waits. Check the final text for
   every assertion as usual. Record the time from just before the trigger
   through the end of the final reads.
3. In a fresh container with the same snapshot and viewport, run only the
   setup. Omit the trigger and subsequent waits. Hold for the measured
   interval rounded up to milliseconds, with a minimum of 100 ms. Allow
   the usual two animation frames and read the change targets. Each must
   still show the starting text. A failure to find that text blocks the
   journey even when the main run passed both comparisons.

A stopped primary action fails the journey. Unreached observations stay
unverified. A control is unavailable if the interval exceeds 2,500 ms,
the runner cannot provide valid evidence, setup fails, a request is
blocked or a page error occurs during replay. Missing evidence prevents
a pass. A confirmed failure retains priority over missing evidence.
The control tests the absence of the action. Performance, layout and
accessibility findings come from the full journey.

## Evidence and limits

A journey with changes includes `selectors` and a `transition` object.
Record the one-based trigger step, action, replay delay in `controlMs`
(null before replay is attempted) and ordered checks. Each identifies
the one-based assertion and its reference. `before`, `after` and
`withoutAction` are individual statuses. `mismatches` still describes
only final text. Mark the matching checklist assertion with `change: true`.
MCP checks the references, trigger, execution order, statuses, paired
views and slot budget. Repairs repeat all checks in both candidate audits.

This is sampled behavior. Scheduling and rendering can differ across
containers. An autonomous update outside the sampled interval can escape
detection. Reading a target may scroll it into view. A passing indicator
does not establish persistence, a backend write or universal causality.
Use a target that exists in both states and a separate requirement for
any lasting effect.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test transitions`,
`make check-transitions check-browser check-scenarios check-locators`,
`make check-explore check-repair check-mcp` and the
[walkthrough](../../README.md#verify-that-an-action-changes-the-result).
No dependencies or storage changes. Upgrade CLI and MCP together.
Older releases reject the syntax. Removing `from` or reverting to
`shows` restores the weaker final-only check.

[ADR 0035](0035-reload-checks.md) adds an optional exact field comparison
before and after one reload in the primary journey.
