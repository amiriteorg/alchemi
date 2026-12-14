# ADR 0088 — Swift contextual identifiers

## Problem

The pinned Swift grammar can interpret identifiers as keywords, preventing
a complete static index. The [small fixture](../../fixtures/swift-context)
reproduces three cases in code accepted by the Swift compiler.

| Expression | Initial syntax | Required binding on retry |
| --- | --- | --- |
| `(any as? NSNumber)?.doubleValue` | Existential type inside a parse error or broken navigation | Parameter named `any` on the enclosing function |
| `yield = readValue(key)` | Broken control transfer | Earlier property named `yield` on the type containing this initializer |
| `weak.score = nil` | Ownership modifier in an error | Earlier local named `weak` in the same statements block |

## Decision

Keep a clean parse untouched. For Swift input with errors, collect at
most 256 candidate token ranges. Change the case of one ASCII byte per
site in a private buffer and parse once more. Reject a remaining error,
a mismatched range, or a token that is no longer an identifier in the
expected expression. Match declarations by scope in the new syntax tree.
For a cast, stop after 32 ancestors or at an intervening closure, type or
initializer. This is a conservative syntax check. It cannot resolve types,
compiler flags or overloads.

The index, inspection and trace commands always read names and locations
from the original source. No source on disk changes. A rejected file still
stops the request with exit 2. Existing successful parses and cache rows
are unchanged. Earlier failures did not produce cache entries. Rolling
back the parser restores those failures on a fresh parse. Use a fresh
cache directory when testing a rollback.

## Verification

Run the adapter `swift_names` test, CLI index, inspect and trace tests,
the [test trace suites](0086-test-paths.md) and MCP tests. Include remote
scope names, malformed syntax, Unicode, CRLF, real keyword uses, nesting
and site limits. Compare the synthetic fixture with Xcode on a Mac.

```sh
platform="$(xcrun --sdk macosx --show-sdk-platform-path)"
xcrun swiftc -typecheck -sdk "$(xcrun --sdk macosx --show-sdk-path)" \
  -I "$platform/Developer/usr/lib" -F "$platform/Developer/Library/Frameworks" \
  fixtures/swift-context/*.swift
```

This command is for the fixed fixture only. Project compilation and test
execution remain separate, opt-in operations inside disposable guests.
