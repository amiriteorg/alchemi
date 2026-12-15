# ADR 0179 — Connect agents to operator reports during setup

## Context

Agents can read [selected tests](0141-operator-evidence.md) and
[comparisons](0178-python-comparison-evidence.md) with a manual launch.
The [setup command](0144-agent-setup.md) could not test those arguments.
The [hourly connection](0169-hourly-agent-setup.md) must keep its
repository and PR checks when results are attached.

## Decision

Support repeated `--test-evidence SHA256=/absolute/path` and
`--python-comparison SHA256=/absolute/path` in setup. Allow only these
two options to repeat. Use the existing report limits, strict encoding
and external file checks. Continue to reject execution flags, duplicate
single options, in-tree outputs, and combinations with feedback template
creation. The operator chooses each report and vouches for its origin.

Start the real read-only server. Call each configured report tool and
check the ordered digests, commit and snapshot. When connected to an
inbox, require the same identities there and the same reviewed commit.
Accept failed or incomplete tests when their evidence is valid. A
scheduled selection may add setting differences. Keep checking its
own approval and verdict independently. Recheck report bytes before
emitting private settings. Setup still returns 0 for a valid connection
and 2 on failure. Never overwrite an existing client configuration.

## Rotation

For hourly connections only, allow the two pinned sources alongside
existing static options. Check the current origin, local history, review
age, PR scope and matching commit on direct reads. Read the brief again
after planning to detect rotation. Check the same boundary for the
inbox and next actions. A valid new brief still delivers static findings
if old pins no longer match. Warn for each unavailable source. Preserve
the other results and withhold the invalid set.

Local and manual historical tools retain their original semantics.
With a scheduled handoff, direct historical reads can outlive that
generation. The inbox never carries an old result to a new commit.
Always compare `headCommit` with the intended revision. No report
proves the working tree, grants a test run or establishes a repair.

## Verification and rollback

Run the 0144, 0169 and 0178 suites. Exercise both output formats,
multiple reports, mixed revisions, damaged files, scheduled failures,
origin changes, branch advances, PR identity and target replacement.
Omit the pin options and regenerate settings to disconnect the reports.
No worker changes or data migration are required.
