# ADR 0051 — Browser performance budgets

## Context

[Browser journeys](0006-browser-journeys.md) already measure load, LCP, CLS,
interaction timing and horizontal overflow. They run axe on the final page.
A correct answer and a stable layout can still mask expensive synchronous
work. The inventory fixture repeatedly reads geometry after a write and
blocks the main thread while returning the correct stock count.

## Decision

Add an optional nonempty `performance` object to JSON journeys. Its limits
participate in snapshot identity. The guest receives only a profiling flag.
The host checks measurements against inclusive maxima, emits a blocking
`budget.*` finding for each excess and withholds a pass if any required
measurement is missing. Other failures take precedence. Existing journeys
omit the object and retain their original reporting and measurement path.

Use [Chromium performance counters](https://chromedevtools.github.io/devtools-protocol/tot/Performance/)
on the main page. Subtract the baseline before entry navigation from the
reading after assertions, before axe or persistence probes. Round script
and layout durations up to milliseconds. Counter resets or missing counters
yield no sample. Measurements include browser automation overhead and can
vary with machine load. The independent transition replay runs without
profiling and supplies no measurements to the primary journey.

Observe the final main document from an isolated world installed before
navigation. Count [render-blocking entries](https://developer.mozilla.org/en-US/docs/Web/API/PerformanceResourceTiming/renderBlockingStatus)
and record the longest event duration with an interaction ID. The event
observer uses a 16 ms threshold. Events may be absent, including for a
successful interaction. Use this metric for individual lab checks only.
Field INP requires a different sampling method. Never export resource URLs,
event targets, page contents, raw traces or form values.

The host sums the snapshot sizes of distinct local paths served during the
primary run, including reload and restart. Use UTF-8 bytes for text and
decoded bytes for binary files. Repeated fetches count once. This measures
the set of loaded assets, independent of compression and HTTP headers.

## Evidence and compatibility

JSON and MCP expose `performance.limits`, `performance.sample` and the existing
`worstInteractionMs`. Static and unusable runs have a null sample. Profiled
journeys include selector kinds so MCP can check step counts and recompute
status. Text and HTML pair each observed value with its limit. Older clients
can omit the new fields when projecting reports. Upgrade both CLI and MCP
before enforcing a new budget. Remove the object to revert to ordinary journeys.

`make check-browser` runs the seeded slow page and the corrected control,
isolates a failure caused solely by asset size, opens the report in mobile
Chromium and checks the stdio projection. The unit tests cover exact limits,
binary sizing, absent measurements and the host-only threshold boundary.
