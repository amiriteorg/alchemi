# ADR 0063 — Verify operator-defined iOS journeys in XCUITest

## Context

A repeated green UI suite can omit the feature under review. The [Xcode
worker](0053-xcode-tests.md) already isolates builds, creates simulators,
sets appearance and Dynamic Type, and returns per-test observations. Reuse
that protocol. Keep existing test sources, command defaults and ordinary
report shapes intact.

## Decision

`alchemi xcode-test --journeys FILE` takes an absolute, external operator
contract with a project and at least one simulator. The project needs an
iOS 17+ UI test target in the chosen shared scheme. Give that target a
dedicated Swift source file containing just `// alchemi:journeys:v1` with
an optional final LF. Expand that marker only in the outgoing snapshot.
Refuse any other contents. Recheck the contract after each guest run and
the project after all destinations. Never run candidate builds on the host.

### Contract

[Version 1](../../fixtures/ios-journeys/contract.json) is a strict JSON
object up to 16 KiB. Unknown fields, repeated journeys and duplicate audit
types are errors. The source path is relative to the project root. Project
stem, UI target and accessibility identifiers use 1–96 ASCII letters,
digits, dots, underscores or dashes. The file selects no scripts, Swift
expressions, build commands, permissions, device, timing policy or endpoints.

- Supply one to five journeys. Each has a button identifier in `tap` and
  a distinct result identifier in `appears`. An optional `via` list taps
  up to four navigation buttons first. Match exact accessibility identifiers.
  A button must be unique, enabled and hittable.
- Each journey generates two tests. Both launch the app, follow the same
  navigation, find the trigger and require the result to be absent.
  One taps and waits up to three seconds for one hittable matching element.
  The other omits that tap and checks for absence during the observation
  window, then checks the button is still available. Polling samples UI
  state and cannot exclude arbitrarily brief changes between observations.
- Each optional launch-screen audit generates a fresh test using Apple's
  [accessibility audit API](https://developer.apple.com/documentation/accessibility/performing-accessibility-audits-for-your-app).
  Supported [checks](https://developer.apple.com/documentation/xcuiautomation/xcuiaccessibilityaudittype)
  are `textClipped`, `dynamicType`, `hitRegion`, `contrast` and
  `sufficientElementDescription`. Xcode records issues as test failures.
  The tests run on the initial screen only. A case failure may also be
  caused by launch or automation problems. Inspect failures privately.

### Evidence

Each generated method includes its ordinal and the SHA-256 of the exact
contract bytes. Derive the expected test URL from the project stem, target,
class and method. Require its SHA-256 in a UI bundle on both attempts for
every device. Unrelated tests, a wrong target, a changed Xcode URL format or
a filtered scheme cannot substitute for a missing case. The existing suite
stability, count and time checks apply to the entire expanded suite.

Only with the option, each destination gains `uiChecks`. Each row includes
the hashed ID, kind, one-based journey number or audit type, and two
statuses. A null means that attempt did not supply the required UI case.
Missing coverage prevents a pass. Existing failures take precedence.
Discard generated line numbers because they have no checkout counterpart.
The report excludes identifiers entered in the contract, test names, app
text, messages, screenshots and generated Swift. Do not put secrets in
the contract. Generated code is visible to the guest. The app can persist
state between launches within one attempt. Use deterministic initial data.
Each complete suite runs in a fresh VM.
As with other Xcode tests, code in the guest can influence its own results.

## Verification and rollback

Use the CLI and core Xcode tests, `ALCHEMI_TEST_IOS=1 make check-macos-vm`
and `make check-ios-journeys`. The latter requires Apple silicon, Swift 6,
XcodeGen and a compatible runtime with compact and Max iPhones. It generates
only the fixed [synthetic project](../../fixtures/ios-journeys/project.yml)
in a temporary directory, builds the real worker parser, and exercises both
sizes with large text. XcodeGen is test-only. It generates the Xcode project
from reviewed YAML without vendoring generated project files. Its
[license is MIT](https://github.com/yonaskolb/XcodeGen/blob/2.46.0/LICENSE).
Run the [pinned guest checks](../../tools/macos-vm/README.md) separately.
The host fixture cannot establish VM session permissions or live transport.
Remove the flag to restore the previous behavior. No image, wire format,
stored report or database migration is needed.
