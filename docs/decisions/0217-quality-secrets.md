# ADR 0217 — Check committed files for secrets in project quality

A web syntax review misses credentials in configuration and other stacks.
An imported scan can belong to a different commit. Scanning the checkout
would also include private edits or miss a tracked file hidden by ignore rules.

## Decision and trust boundary

Extend [project quality](0216-project-quality.md) with an optional Gitleaks
check. The CLI reads all blobs from the resolved Git tree, including dotfiles,
binary data and symlink contents. The guest receives plain files, never links.
An unsupported entry such as a submodule or any exceeded input budget makes
the check unverified. No partial tree goes to the scanner.

Reuse the [local analyzer](0042-local-analyzers.md) guest, limits and adapter.
The operator trusts the local Docker engine and pins the policy in the image.
The image gives the guest UID ownership of the rules and cache so a
restrictive build umask still works on the read-only filesystem.
The project controls bytes and paths, never the command, endpoint or policy.
Keep only validated rule IDs and locations in private output. Discard raw
errors and incomplete reports. Filename and rule metadata may be sensitive.
Gitleaks directory mode does not attest per-file coverage or Git history.

Core owns the independent result and exit policy. A match requests review.
An unavailable scan takes precedence for exit status while preserving the
other evidence. Neither outcome changes web, test or requirement verdicts.
This adds no rules, dependencies or default scanner. Existing v1 output is
unchanged unless the caller selects both new flags. Consumers requiring this
check must verify its presence and image as well as the commit.

## Verification and rollback

Run core quality tests, CLI review tests, `make check-review check-mcp`,
`make check-analyzers` with the fixture image and the full profile. Exercise
committed hidden configuration, edits, redaction, invalid evidence, clean
results and a missing engine. Omit both flags to resume ordinary quality
checks. Consumers that require secrets evidence must reject older output.
