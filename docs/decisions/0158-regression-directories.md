# ADR 0158 — Place a generated regression beside a selected test

## Decision

Pytest can restrict discovery to specific directories. A root-level
proposal may catch a mutation during explicit replay and then never run
in CI. Keep root generation as the default. Allow an operator to pass
`--test-directory tests/unit` for generation and adoption. The equivalent
batch option is `"regression": {"directory":"tests/unit"}` with the existing
`--py-regressions` opt-in. The plan digest covers this choice.

The directory must directly contain a file in the approved selection.
Accept up to eight slash-separated components of 1–32 ASCII letters,
digits, underscores or hyphens. Reject leading hyphens. Use the same
destination in the recorder, staged snapshot, control runs, generated
diff and adoption check. Check the Git entry and reject occupied paths
and symlink parents in the checkout before publishing a proposal.

[Adoption](0150-test-adoption.md) still requires one direct child
adding only the generated regular file. At every ancestor, require the
same entries in order, permitting only the specified existing subtree
to change its object ID. Compare siblings including modes, gitlinks,
empty trees and non-Python files. At the destination retain the same
single-addition proof, fresh generation, diff ID and control requirements.

## Compatibility and privacy

Upgrade readers before changing the plan. The new path appears in the
proof, the inbox and the agent's verification instructions. Both readers
check the directory against selected tests. An invalid proposal leaves
the gap visible. The worker also compares the exact destination against
the operator plan. Private examples and patches stay with the operator.
Legacy readers may withhold nested proposals. Existing root-level proof
formats and exit codes are unchanged.

## Verification and rollback

Run the 0150 suites, including nested generation, adoption and invalid
directories. Check normal discovery separately in an isolated project
environment before accepting a test. Explicit replay cannot establish
that the ordinary CI command includes a file. To revert, use the boolean
plan with a fresh digest and omit the flag. Regenerate proposals because
the reviewed diff commits to the destination.
