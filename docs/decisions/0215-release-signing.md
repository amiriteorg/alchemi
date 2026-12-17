# ADR 0215 — Sign reviewed CLI statements on main

The [0.1.0 packet](../release-0.1.0.md) requires signature verification
before creating a tag. Signing in PR builds or waiting for a tag would
violate that order. Use a manual [signing workflow](../../.github/workflows/release-sign.yml)
on the reviewed main commit. Keep building and publication separate.

## Authority and inputs

Only the owner's account may dispatch a first attempt in this repository.
The release environment requires @wckdboy and a main branch rule. Disable
admin bypass. The sole maintainer can approve their own run. This offers
a separate deliberate approval, with no second human. A maintainer account
or trusted runner compromise can still defeat the check. Protect edits to
the workflow, validator and environment as changes to signing authority.

The job grants only read access to contents and OIDC token issuance. It
runs the validator from the selected commit. It never builds candidate code
or fetches PR artifacts. Check the live environment rules and current main
again before signing. An API failure or mismatch stops the operation.

The default rehearsal signs a fixed test message digest under a distinct
predicate. For a real release, the owner supplies the exact public statement
and separately reviewed digest. Require the current source, engineering kit,
target, version, evidence references, archive, SBOM and Mac disk image as
applicable. Reject duplicate fields and unexpected subjects. These checks
cannot authenticate the private build or establish notarization. Review
both before dispatch. Workflow inputs, the statement, signature, signing
metadata and transparency entries must be safe to disclose publicly.

Use [Cosign 3.1.6](https://github.com/sigstore/cosign/releases/tag/v3.1.6)
(Apache-2.0) pinned by Linux binary SHA-256 for keyless blob signatures.
[Upload Artifact 7.0.2](https://github.com/actions/upload-artifact/tree/cf430e030ddbb5b0abf93d22962f4752f3646cd9)
(MIT) retains only two public files for independent verification. Both
tools are confined to the signing job. Neither ships in the CLI.

## Certificate identity

[The first rehearsal](https://github.com/amiriteorg/alchemi/actions/runs/49962273693)
signed the test statement, then stopped at verification. The runner's
`GITHUB_WORKFLOW_REF` starts with the repository owner. Prefix it with
`https://github.com/` to match the certificate and the operator command
exactly. Keep the workflow path, main ref, OIDC issuer and source SHA
checks. A failed verification must prevent bundle delivery.

## Verification and rollback

Run `python3 -IB tools/test_release_statement.py`, `make check`,
`actionlint`, `zizmor --offline .github/workflows/release-sign.yml`,
`./.agents/bin/eng audit-actions` and the full profile. Test both target
shapes, changed inputs, stale source, missing subjects and weakened settings.
After merge, [rehearse](../release.md#sign-and-verify-a-statement) and check
the signature independently. Require tampering to fail. A disabled or
skipped job supplies no evidence.

To withdraw signing authority, disable the workflow, cancel pending jobs
and revert the signing change through review. Preserve environment protection.
Treat any suspect signatures as withdrawn under the packet's incident policy.
