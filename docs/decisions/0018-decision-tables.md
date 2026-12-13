# 0018. Check every declared combination in a decision table

Accepted

## Context

The [pricing rewrite](../../fixtures/rewrite-price) passes the examples for nine and eleven items. At ten, the discount is missing. In the [Python shipping example](../../fixtures/delivery), an express order at the free standard delivery threshold gets the wrong fee. Both project suites miss these errors. A reviewer can specify a small domain and a policy independently of the generated implementation.

## Decision

A version 1 requirement can include a single table. The CLI compiles its Cartesian product to positional function calls after explicit cases and before checklist additions. Every combination must match exactly one row and every row must be used. Matching uses equality, integer comparisons, intervals and a wildcard. Answers are literals or a checked integer multiplication and addition on one argument. Both intermediate and final numbers must fit the exact integer range shared with JavaScript. No expressions are evaluated from the contract.

The compiler checks cardinality before allocating the product. The existing limit of 32 execution slots applies across the audit. Reject conflicting expected values for the same table call across all requirements and Markdown additions. Validate expanded calls through the usual module, runtime and size checks. Use the existing sandbox for each call and compare results on the host. A preview keeps each result unverified.

The snapshot includes the serialized rules as well as derived cases. A different rule with the same answers can invalidate an earlier audit. The report identifies cells by one-based row and argument positions, with the last input changing fastest. Table mismatch evidence omits values. The SDK server checks shape, order, row coverage, case boundaries and target consistency, and retains each observed outcome for repair verification. Comparisons preserve rules and remove derived calls before exporting a new contract.

## Consequences

The [pricing](../../fixtures/decision-tables/bulk.json) and [delivery](../../fixtures/decision-tables/delivery.json) examples exercise single and multiple arguments. Exhaustive coverage applies only to the supplied values. A reviewer still needs to check the policy itself. A larger domain requires a narrower selection or separate contracts. The runtime cost grows with the number of combinations.

Use `audit --expand-tables` for inspection or compatibility with a client that accepts literal cases. Keep that export and generated regression patches private because they contain example values. Literal contracts lose row provenance and use ordinary mismatch messages. Re-audit after changing the contract. Run `make check-tables` for the Node and Python examples, comparison export, repair, test generation and stdio evidence checks.
