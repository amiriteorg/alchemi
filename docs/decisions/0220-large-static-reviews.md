# 0220. Bound larger committed reviews

The Trigon engine contains about 246 MiB of Rust source. Its base revision
alone exceeds the 64 MiB review limit. Reviewing only changed files could
miss unchanged callers, and partitioning by directory could hide imports.

For static comparisons of two commits, a trusted operator may pass
`alchemi ci --base <revision> --large-snapshot --output <directory>` or
set the action input `large-snapshot: 'true'`. This raises the aggregate
limit to 320 MiB for each revision. Both snapshots, decoded data and
analysis results can be resident together. Provision runner memory accordingly.

The default stays at 64 MiB. The 20,000 file and 2 MiB per file limits,
path accounting, policy, growth budgets and finding rules are unchanged.
Runtime contracts reject the option, and so did nightly inventories before
[ADR 0251](0251-ci-scope.md). A limit failure still prevents a clean verdict.
