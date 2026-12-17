# ADR 0207 — Optional GitHub code scanning for complete inventories

A PR report contains changes relative to a base. Sending it as the full
inventory could close unrelated alerts. A failed parse could have the
same effect. Preserve the [local CI artifacts](0050-suggest-only-ci.md)
and add a separate delivery option to the trusted GitHub Action.

## Authority and scope

The default remains offline during analysis. Only a trusted GitHub.com
schedule or manual workflow on the current default branch can opt in.
Give that job contents read and security-events write. Isolate it from
PR jobs, comment publishing and sandbox execution. The workflow, Action
revision, CLI and temporary directory must be trusted. The proposed
checkout never receives the job token. A malicious workflow with a write
token could bypass any Action check, so protect workflow changes and
avoid sharing runners with untrusted builds.

After the CLI exits, require a full static snapshot, both commit and
snapshot pairs equal, no comparison, no unparsed files and a matching
verdict. Rebuild the expected SARIF run from the JSON findings, including
the occurrence index, fingerprint, URI, severity, location and message.
Compare the whole run before constructing the upload. A mismatch or
unsupported format withholds delivery. Do not silently drop results.
Keep the local files byte-for-byte unchanged.

The upload contains repository paths, finding messages, commit IDs,
rule IDs, location data and fingerprints. Check local rule messages for
sensitive data. Send neither the evidence strings used for fingerprinting
nor source files. Use the existing occurrence-sensitive identifier as
GitHub's tracking fingerprint. Its stability depends on path, rule,
evidence and duplicate order. A move between files can produce a new
alert. Reserve one analysis category for the full static inventory.

## Transport and failure

Use the [GitHub REST API](https://docs.github.com/en/rest/code-scanning/code-scanning#upload-an-analysis-as-sarif-data)
with fixed endpoints and no redirects. Require the live numeric repository
ID, owner and repository name, default branch and tip to match the run.
Serialize jobs per repository. A branch can advance after the read.
The submitted SHA always identifies the reviewed revision.

Refuse more than 5,000 results or more than 10 MB compressed to avoid
[truncation or rejection](https://docs.github.com/en/code-security/reference/code-scanning/sarif-files/sarif-support).
Check processing by ID, ignoring response URLs. Only a complete response
confirms delivery. Limit the poll count and request duration within the
existing Action deadline. Do not retry a write on uncertain delivery.
Keep local verdict and artifacts available when the upload fails.
A clean inventory can legitimately clear alerts. Roll back by removing
the input and job permission. That does not delete existing analyses.

## Tests

Run the ADR 0050 suites. Use temporary Git repositories, the real CLI
and an in-memory API to check exits, duplicate findings, encoded paths,
a clean inventory, Rust guards, stale references, tampering, withheld
incomplete evidence, transport errors and asynchronous completion.
Validate a representative payload against SARIF 2.1.0 locally. Simulated
delivery cannot verify a repository's live permissions or alert display.
