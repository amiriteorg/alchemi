# ADR 0214 — Connect agents when a changed input prevents a challenge

An approved Python selection can depend on pinned fixtures. When those
inputs change, the worker can report the counts and mark its dependent
challenge unverified. The standalone reader returns the counts before
looking for a challenge. The MCP views also warn that the selection
and challenge are unavailable. Setup used to reject this combination,
both with a missing contract image and after recovery.

## Decision

Keep the independent test report and digest mandatory. Bind the probe to
one generation, project and commit. Require an unverified selection with
the same input counts and baseline as the reader, and no selected receipt.
If the worker planned a challenge, require exactly the unverified status
with no challenge or regression receipt. Validate image observations under
[ADR 0199](0199-agent-image-interruptions.md) independently.

Compare the counts against the server's Git replay. Both read-only views
must agree on warnings. A pending challenge must be unavailable in MCP
even though the standalone reader returns early. Keep contract failures,
missing images, changed inputs and missing test results distinct. Neither
the approval nor any job verdict changes. No new client fields, operator
grants, worker changes or execution tools are needed.

## Verification and rollback

Run the setup and handoff tests, `make check-mcp`, and the organization
tests with `ALCHEMI_ORG_RUNTIME=1` and the fixture images. Cover a restored
contract, a missing image, wrong counts, a missing independent approval,
a contradictory challenge and a stale receipt. Check both MCP views on
matching copies of a project before and after the image returns.

Revert the setup change to reject this combination again. The standalone
reader and the original evidence remain available.
