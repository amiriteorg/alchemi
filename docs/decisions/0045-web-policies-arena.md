# 0045. Local web policies and a labeled Arena benchmark

Accepted for development. Extends [0001](0001-local-scan.md) and
[0041](0041-project-init.md).

## Scope

Reuse the existing Tree-sitter traversal. Syntax evidence can prompt
review without executing candidate code, making a network request or
calling a model. The same adapter handles scans, audits, Git review and
agent checks. Reports retain the existing schemas, severity mapping and
exit codes. A new match can change a scan from exit 0 to exit 1.

Each new finding has medium severity. Confidence describes the syntax
match only. The rules cannot prove an exposure, verify the presence of
a real credential or establish data flow. In particular a sanitizer call
is still a nonliteral expression. Shadowed names, indirect calls and
computed properties fall outside the intended conventions.

- Check direct calls to eval or Function and construction of Function
  with at least one argument. Check direct assignments to innerHTML or
  outerHTML unless the value is a string or unsubstituted template.
- Flag nonblank string and unsubstituted template literals in variable
  declarations and object properties named password, clientSecret,
  accessToken, authToken, apiKey or privateKey. Match ASCII case
  insensitively, removing hyphens and underscores in keys up to 32 bytes.
  No dictionary lookup, value classification or credential validation.
- Check literal MD5, SHA1 and SHA-1 algorithm names without regard to ASCII
  case in direct crypto.createHash and crypto.subtle.digest calls.
- Only a version 2 project can set `required_route_guard`. Accept an ASCII
  identifier spelling of 1–128 bytes. Match literal paths on app or router
  for get, post, put, patch, delete, all, head and options. Require the exact
  middleware identifier between the path and the last argument. Ignore
  one-argument settings reads. Global registration and arrays of handlers
  cannot establish compliance with this explicit registration policy.

## Privacy and compatibility

Use host-defined messages. Security finding IDs use the rule, relative
file, enclosing symbol, node kind and occurrence. Literal values, routes
and child expressions stay out of these IDs. Reordering two occurrences
of one rule can change their association. Existing rules retain their
token fingerprints. Source hashes explicitly requested for SARIF and
snapshot hashes still cover the full source.

Include the middleware name when present in audit and MCP snapshots.
Check policy equality before sandbox previews and at audit completion.
Unconfigured snapshots retain their existing inputs. Static Git review
continues using the same fixed policy on both sides. A candidate cannot
silence that review with project settings. To undo the new scan behavior,
remove the guard option and use the documented disabled rule IDs. Remove
new settings and IDs before downgrading to a CLI that rejects them.
No new dependency or stored state is required.

## Measurement

`arena run` scores the built-in web adapter. The binary embeds the
[checkout](../../fixtures/checkout), [math](../../fixtures/math) and
[profile](../../fixtures/profile) fixtures plus paired
[web policy samples](../../fixtures/arena).
The two new sources are stored as text so the benchmark remains separate
from ordinary fixture scans. Their logical extensions select the parser.
Only synthetic values appear in the benchmark. The CLI ignores working
directory inputs and uses an embedded reference configuration.

Hash the configuration, independent expected labels and ordered file
names and bytes with the existing length-prefixed SHA-256 function.
The integration test pins this corpus ID and the positive count.
Review label changes independently before updating the baseline.
Consume each expected file, rule and starting line once. Count duplicates
and unexpected locations as extra, unmatched labels as missed. Precision
divides matched labels by observed findings. Recall divides them by labels.
Undefined ratios are null. Normalize extras against physical lines including
comments and blanks. A wrong line counts as both a miss and an extra.

After one reference pass, measure 21 independent parses and sorted result
collections with a monotonic clock. Use nearest-rank percentiles. Fail with
exit 2 on parse errors or inconsistent observations. Exit 1 for any mismatch
and 0 for an exact match. JSON reports only scores, differences, versions,
corpus identity, timing and basic host characteristics. The existing CI
command runs the exact-match test. Timing is informational. This sample
cannot estimate production accuracy or compare competing tools.

## Verification

Run the policy, Arena, scan, init, audit, import and review CLI tests,
`make check`, `make check-typescript`, `make check-mcp`, `make check-sandbox`,
`make check-audit` and `make check-review` with their documented inputs.
Run `target/release/alchemi arena run` after the release build. Test duplicate
reports, misplaced lines, wrong rules, literal privacy, stale policies and
controls separately from the benchmark.
