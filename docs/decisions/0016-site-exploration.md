# 0016 · Explore a local site before writing acceptance journeys

## Context

A generated website can arrive as a folder of static assets. Without
expected outcomes, an [audit](0005-repository-audit.md) cannot confirm
product requirements. It is still useful to find broken links, layout
problems that only appear after interaction and controls that do nothing
obvious. The [studio fixture](../../fixtures/explore-studio) has examples
of all three.

## Decision

Add `explore` as a separate CLI command. Keep `audit` and its mandatory
journey assertions unchanged. The CLI inventories browser assets, calls
the existing browser runner and checks freshness. The core library owns
status and evidence. The opt-in `alchemi_explore_site` MCP tool rechecks
coverage, outcome consistency, summary and exit code. It accepts a single
optional page, with no arbitrary actions, scripts or selectors.

- Select all HTML pages or up to eight named pages. Reject a larger default
  selection. Run both mobile (390 × 844, touch) and desktop (1440 × 900).
  Snapshot identity includes the eligible asset names and bytes, image ID,
  selected pages and control limit. Re-read the site before output.
- After load and a 125 ms wait, inspect the top-level document in an isolated
  JavaScript world. Collect initial load, paint, layout shift, horizontal
  overflow, page errors, request failures and axe rule counts. A blank
  result uses text and media or form element presence as a heuristic.
- Consider visible, enabled buttons, button roles, submit, reset and
  checkbox inputs, summaries and same-origin links in document order.
  Skip explicit downloads and external or unsupported links. Exclude hidden,
  inert and disabled controls. Exercise the first four per view by default,
  configurable from one to eight. Desktop discovery also records the first
  time each sample receives focus at entry or after up to 32 real Tab events.
  A missed control needs review. This does not establish keyboard activation.
- Each interaction starts from a fresh page in a new container. Re-identify
  the target by ordinal, kind and child positions. Check for spontaneous
  changes over 150 ms, then tap or click and observe after 300 ms. Compare
  rendered text and selected form, disclosure and ARIA states within the
  sandbox. Record URL changes, missing local navigations, unresolved
  fragments, blank results, new errors and expanding horizontal overflow.
  A bare `#` cannot by itself show a successful navigation.
- Recheck silent controls and apparent action failures from clean state.
  Disagreement is inconclusive. A repeatable missing page, unreachable
  control, error, blank result or overflow fails the view. Entry failures
  and serious or critical axe violations also fail it. Otherwise a blocked
  request, invalid browser result, unstable control, unresolved fragment,
  missing desktop focus, silent action or truncated control sample leaves
  the view incomplete. A failed view takes precedence over incomplete views.
  A clear report has no bearing on whether an unspecified promise is met.

## Isolation and limits

Keep [the browser isolation model](0006-browser-journeys.md). Only use a
trusted local Docker engine and pinned image. No new dependencies. Only
browser assets enter Chromium. No host mounts, live development servers,
package scripts, device credentials or outbound requests. Treat every page
and link as untrusted. Keep page text, input values, link destinations,
control labels, state digests and raw logs out of the report. Relative page
filenames, child positions, measurements and observations remain visible.

The existing 8 MiB, 1,000 asset and 64 KiB browser reply caps apply. Bound
candidate controls and observed fields to 2,000 each, text to one million
UTF-16 code units and selectors to 64 levels. Unsupported inputs can yield
incomplete evidence. A view can need one discovery run plus two launches
per sampled control. Each launch retains the ten-second Docker deadline.

Static files cannot reproduce remote services, server-side rewrites or
deployment headers. A missing page can indicate a missing build artifact.
Dynamic content may change between attempts or reuse a selector. A slow
update, animation, canvas change or successful side effect can look silent.
A changed value may still be wrong. Frames, shadow trees, multi-step flows,
page intent and manual assistive technology checks need separate review.

## Compatibility and rollback

Run `make check-explore` and `make check-browser` with the same local setup.
Existing CLI, browser journeys and agent settings continue to work without
the new switch. Stop using `explore` and remove `--enable-exploration` to
roll back. No site files or stored project state require migration.
