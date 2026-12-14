# ADR 0111 — Pin committed test data for Cargo

## Problem

The [offline Rust harness](0110-rust-tests.md) omits data files.
A package may include a JSON corpus and a client contract at compile
time. Staging all adjacent files would give every build script and
test access to unrelated repository contents.

## Decision

Allow an operator to add up to 32 distinct `--fixture PATH=SHA256`
arguments to Cargo plans and runs. Select literal repository paths
from the same Git tree as the Rust inputs. Apply the existing visibility
rules. Reject known build metadata, directories, symlinks, executable
files and extensions outside json, csv, txt and ts. Require UTF-8
without NUL, at most 256 KiB per fixture and a lowercase SHA-256 digest
over the exact blob bytes. Keep the aggregate file and byte limits.
Invalid selection exits 2 before a plan or guest is produced.

The CLI reports the sorted path-to-digest map only when populated.
The existing snapshot covers all selected paths and bytes, so pin order
has no effect. A different selection requires review of a new snapshot.
All staged contents are readable by untrusted guest code. Avoid
sensitive inputs. The guest protocol, test verdict and isolation stay
unchanged. Standalone compilation still accepts one Rust file.

## Verification and rollback

Run the ADR 0110 checks. Compare plans after deleting and modifying local
copies. Check the count, size and mode boundaries, stale snapshot pins
and incorrect digests. Exercise two compile-time includes in Docker and
withhold one input to confirm a missing file prevents a passing verdict.
Omit all fixture flags to restore the previous selection and output.
