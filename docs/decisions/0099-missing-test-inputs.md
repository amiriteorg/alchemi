# ADR 0099 — Missing input diagnostics for selected Python tests

## Decision

An isolated test may fail because its fixture, script or tool was left
out of the approved inputs. A failure count alone can make it difficult
to decide what to review. Make path correlation opt-in with
`run-tests --head REV --diagnose --diagnose-inputs`. Preserve the existing
report, guest request and selection identity when the option is absent.

## Data flow

The host lists the resolved Git tree with the existing listing limit.
Consider only regular committed files in modes 100644 and 100755 whose
names meet the manifest path rules and fit in 512 UTF-8 bytes. Exclude
already supplied files. Reject more than 8192 eligible entries. Sort by
path and send the guest only the additional SHA-256 path hashes and
commit ID. Bind the mode, commit and table digest to the selection and
per-file guest request. No additional file contents enter the guest.

For a FileNotFoundError, the guest compares a literal filename under
/work or a relative filename observed from /work. It never follows an
exception path or parses a message. Require a consistent slot per failing
test identity. Include the slot in the per-case assignment digest. Return
only sorted numeric slots and positive counts for matched cases. Reject
duplicate, unordered or unknown slots, more than 16 distinct matches per
test file and totals exceeding the missing-file count. Invalid or changing
observations leave the file unverified and withhold the matches.

The host reports `diagnoseInputs: true` and includes `missingInputs` only
on repeated observations. An empty array indicates no match. Each entry
contains a Git path, number of matching failed cases and a suggested
category. Python and shell suffixes take precedence over executable mode.
Classify other executable files as tools, recognized data suffixes as
fixtures and remaining files as unsupported. These labels do not establish
contents, availability, safety or eligibility for a pin.

## Agent use and limits

The [approved report](0097-agent-test-results.md) enables the same mode
on a recheck. Rebuild the table for the candidate commit. Preserve all
pins. A commit change can alter the selection even with an unchanged
source snapshot. MCP supplies fixed guidance and compares repeated
matches. Agents cannot add inputs or enable the mode at call time.

Path hashes are guessable. The guest can infer names and fabricate errors,
and matched names appear in local reports. Treat names as untrusted data.
Neither the guest nor its assertions are independent proof. A literal
match may be coincidental, particularly for process lookup. Different
working directories and dynamically generated paths can leave gaps.
Keep credentials, expected answers and unapproved tools out of the guest.
Verify a hypothesis by reviewing the input, changing only the approved
pins and comparing outcomes for identical test identities.

Run the 0098 checks and the live missing_inputs regression for unittest
and pytest. Verify hidden, symlink, untracked and unrelated paths stay
out of the report. To roll back, regenerate the approved report without
the option and update the digest. No persistent index is created.
