# 0033 · Check sites by label and role

Accepted

## Context

The [studio booking form](../../fixtures/studio-booking) has no HTML IDs.
Its controls have labels and roles. An independent reviewer can specify
the flow from the interface without changing the site to make it testable.

## Decision

Extend v1 [journeys](0006-browser-journeys.md) and
[checklists](0032-browser-checklists.md) with one target per action or
assertion. Preserve ID strings in contracts, reports and checklist drafts.
Use exact [Playwright label and role locators](https://playwright.dev/docs/locators)
from the existing pinned browser image. No new dependencies are needed.

| JSON fields | Markdown | Allowed use |
| --- | --- | --- |
| `id` | `"amount"` | Any element action or assertion |
| `label` | `label "Hours"` | Any element action or assertion |
| `role`, `name` | `button "Preview cost"` | Any element action or assertion |
| `role` | `status` | Wait or assert on one matching element |

Keyboard presses keep their existing key syntax. Reject mixed selectors,
unknown keys, duplicate assertion selectors and arbitrary expressions.
Names and labels contain 1–256 UTF-8 bytes with no controls, outer spaces
or repeated spaces. Roles are limited to `button`, `link`, `textbox`, `searchbox`, `spinbutton`, `combobox`, `checkbox`,
`radio`, `switch`, `tab`, `menuitem`, `heading`, `status`, `alert`,
`region`, `dialog`, `listitem`, `cell`, `row`, `option` and `progressbar`.
A valid role does not guarantee that the matching control supports the
requested action. Keep waits explicit for asynchronous changes.

The CLI sends target descriptions and required action values to the
offline runner. It keeps assertion text on the host. A role's name can
be derived from its text, so avoid putting the answer in the name.
Prefer a stable independent name or an unambiguous role. A successful
match does not prove accessibility or coverage of every interaction.

## Evidence

For a journey with at least one label or role, include `selectors` with
ordered `steps` and `assertions`. Each entry records `by` as `id`, `key`,
`label` or the supported role. Record an optional `problem` for a failed
lookup. The runner counts matches at inspection time. Zero gives
`missing`, more than one gives `ambiguous` and one unusable match gives
`unavailable`. The DOM may change after the failure. A failed key
operation also uses `unavailable`. Never choose an arbitrary match.
After a stopped action, skip all remaining actions and text reads.
Visible text differences on a usable target have no lookup problem.

Preserve literal ID mismatches. Other targets use `@N` for the one-based
position among all assertions, including ID assertions. That prefix is
outside the ID alphabet. Checklist traces use the same reference.
Reports omit name and label strings, entered values and page text.
Local requirement titles and explicit drafts can contain sensitive data.

The MCP projection checks selector counts, mismatch positions, problem
locations, paired viewport target types, runtime metrics and verdicts.
Repair verification remains bound to the entire contract and checklist
snapshot. Changing a name requires a new audit.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test locators`,
`make check-locators check-browser check-explore check-scenarios` and
`make check-repair check-mcp`. Exercise the
[walkthrough](../../README.md#check-a-page-without-html-ids).
Upgrade the CLI and MCP together. The CLI supplies the browser script
for each invocation. Existing ID-only contracts need no migration.
Older binaries reject the new syntax. To revert, use existing stable IDs
where available or retain the newer CLI for sites without them.
