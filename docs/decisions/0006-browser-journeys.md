# ADR 0006 · Browser evidence for repository audits

## Decision

Add optional `journeys` to version 1 requirements. Existing contracts keep the same output
when they contain no journeys. Older binaries reject this unknown field. Upgrade the CLI and
MCP together before using browser checks. Removing the journeys restores the previous behavior.

Each journey starts Chromium in a new container. An in-memory route handler answers GET requests
for the snapshot at a reserved origin. No server listens on the host. This exercises the rendered
DOM, browser event delivery, keyboard focus, navigation and CSS. DOM emulators cannot reliably
measure clipping, hit testing or paint timing. Real browser coverage costs more than function calls.

The operator supplies one immutable local image ID for all Node examples, npm checks and journeys.
Only the browser stage needs Chromium. The optional [image recipe](../../tools/browser.Dockerfile)
uses Playwright Core 1.58.2 (Apache-2.0) for browser control and axe-core 4.11.1 (MPL-2.0)
for accessibility rules in a separate JavaScript world. The Alpine packages identify Chromium
as BSD-3-Clause and DejaVu fonts as Bitstream-Vera. Third-party components retain their own terms.
These tools live in the optional image, outside the CLI and MCP dependency graphs. The test image
on ARM64 was about 1.55 GB locally. Recipe rebuilds can change system packages and the base image.
Review and record the actual image ID when comparing results. No public image is published.

## Evidence

- Actions accept named keys and literal element IDs of 1–128 ASCII letters, digits or the
  characters `-_:.`. Assertion IDs must be unique. Steps cannot supply JavaScript,
  paths outside the snapshot or launch options. The CLI keeps expected text, budgets and
  requirement titles out of browser requests. Actions necessarily supply their input values.
- An assertion checks a single visible target after two animation frames. It scrolls the target
  into view and checks opacity and a center-point hit. An overlay or pointer-transparent target
  can cause a mismatch. A matching string alone cannot prove all pixels are legible.
- The host validates the bounded JSON reply and compares normalized visible text. Browser
  findings use line 1 of the entry page as a journey reference. The report retains IDs, counts,
  timings and requested asset paths. A loaded asset is evidence of a request, without proof
  that every line ran. Git intersection uses loaded files only. Deleted or blocked resources
  may be absent from this list. Source and test counts still refer to code modules.
  `summary.browserAssets` counts all resources eligible for the browser, including JS modules.
- Horizontal overflow compares document width to the configured viewport at entry and end.
  The final top-level document is scanned for axe violations. Iframes, intermediate states,
  manual checks and inconclusive axe rules remain outside the coverage claim.
- The load sample covers initial navigation through the load event. The final document supplies
  buffered LCP and the largest layout shift session window, excluding shifts after recent input.
  The slowest recorded interaction is a maximum over available event timing entries. Field INP
  requires separate measurement. A missing sample stays null. Browser scheduling, CPU and caching
  affect the results. No public network latency is represented.
- A failed interaction, mismatched result, overflow, unhandled page error, dialog, exceeded
  performance budget or serious/critical axe violation fails the journey. Missing required
  metrics, missing browser evidence and blocked requests prevent a pass. Requirements need
  all declared cases and journeys to pass. Other audit verdict rules remain unchanged.

## Isolation and limits

The CLI uses the same local-only container controls as [ADR 0004](0004-npm-sandbox.md).
Chromium failed to create threads under the 64-task cap. Browser stages use a 160-task cap.
The 512 MiB memory limit, CPU limit, read-only filesystem, unprivileged user, dropped capabilities,
no host mounts and disabled network still apply. The browser runner allows 8.5 seconds inside the
ten-second Docker deadline, 1.1 seconds per action and 2.2 seconds for initial navigation.
Use a trusted disposable engine and a reviewed image. The Docker isolation boundary is essential.
Do not rely on Chromium renderer isolation or treat a malicious page as a trustworthy witness.

Browser inputs include only non-hidden HTML, CSS, JS, MJS, SVG, PNG, GIF, JPEG, WebP, AVIF,
ICO and WOFF/WOFF2 resources. Images and fonts in binary formats count at twice their byte
length under the snapshot cap because they use hexadecimal transport. An individual file must
fit 2 MiB. The selected runtime snapshot is capped at 1,000 files and 8 MiB. The browser does
not receive the npm manifest, TypeScript configuration or API data files. Static assets never
enter the npm or function-call payloads. The browser reply is limited to 64 KiB. Report and
MCP metadata may identify repository files. Review generated reports before sharing.

Tests use a deliberately flawed ticket counter, temporary fixes and synthetic pages. Run
`make check-browser` with the local image and socket. It also exercises the real MCP client.

## Checklist journeys

[ADR 0032](0032-browser-checklists.md) adds literal browser scenarios
to checklist items. It preserves existing journeys and pairs the same
steps with one or both viewports. Each run counts toward the audit limit.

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
