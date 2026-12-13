# ADR 0054 — Check a built iOS app before submission

## Context

The [Apple source checks](0044-apple-static.md) see individual repository
files. Target membership, generated settings and packaging can change the
plist and privacy manifest that actually ship. Inspect the built main app
directly. Keep static review separate from [test execution](0053-xcode-tests.md).

## Decision

`app-store-check` accepts a flat iOS device `.app` or an IPA with one
`Payload/*.app`. The CLI starts the embedded reader with
`/usr/bin/python3 -I -S -B`, an empty environment and working directory
`/`. Use the trusted system Python 3.9+ standard library for XML and binary
property lists, ZIP reading and SHA-256. This reuses the Apple image's
dictionary and metadata checks without installing a package. Python is
required only for this command. No project imports, shell, archive extraction,
dynamic loading, signing, network requests or app execution are involved.

Read the main Info.plist, its named executable and the optional root
PrivacyInfo.xcprivacy twice. Require identical derived evidence, including
the digest of all selected bytes. The v1 snapshot ID binds that digest and
the normalized policy. It excludes unrelated resources and ZIP packaging.
Reject direct symlinks, unsafe path components, duplicate archive names
after case folding and normalization, multiple apps, invalid property lists,
unsupported binary layouts and inconsistent observations. Require a thin
arm64 device Mach-O with a build version, executable text and an entry point.
The reader limits CPU time to 15 seconds and the CLI enforces 30 seconds wall
time and 8 KiB for the signal response. Limits include 512 MiB per archive,
16,384 entries, 4 MiB central directory, 128 MiB executable, 8 MiB embedded
signature and 2 MiB per plist. Use ordinary single-volume ZIP with stored or
deflated selected members. ZIP64 and universal or simulator binaries are
outside this version.

## Evidence and operator checklist

- Check resolved [purpose strings](https://developer.apple.com/documentation/technologyoverviews/personal-data)
  for requested capabilities, present but empty fields and executable markers.
  Always location implies [both location keys](https://developer.apple.com/documentation/corelocation/requesting-authorization-to-use-location-services).
  Review camera and microphone requests via AVCaptureDevice, location via
  CLLocationManager and tracking via ATTrackingManager. Contacts and photo
  library checks require a flag or an existing field.
- Compare [privacy API categories](https://developer.apple.com/documentation/technotes/tn3183-adding-required-reason-api-entries-to-your-privacy-manifest)
  with operator requirements and markers for standard defaults, active
  keyboards, available capacity, modification date and system uptime.
  Require a root manifest for these or when explicitly requested. Check
  declared reasons for presence, tracking domains, collection details and
  broad transport exceptions. Review the [bundled manifest](https://developer.apple.com/documentation/bundleresources/adding-a-privacy-manifest-to-your-app-or-third-party-sdk)
  separately for every SDK and extension.
- Inspect structural signing records in the main executable. Flag unsigned
  or ad hoc binaries, debug access and a missing or inconsistent application
  identifier in embedded XML [entitlements](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles).
  DER-only entitlement records are unsupported. Always return
  `signatureVerified: false`. Certificate trust, code hashes, profile
  authorization, distribution channel and actual entitlement validity need
  separate verification.
- Marker matching can include unused code and miss indirect calls, stripped
  references or frameworks. Confirm target usage and purpose wording with
  the developer. Check localizations, approved reason codes, data collection
  and store disclosures manually. Findings reflect file-level evidence.
  A clean report cannot establish eligibility, compliance or approval.

Only typed signals, booleans, fixed category names and the content digest
cross the reader boundary. The adapter assigns rule IDs and prose. Findings
refer to the main Info.plist or PrivacyInfo.xcprivacy at line 1. Signing and
missing-file findings attach to the app's Info.plist. JSON and SARIF share
the same fingerprints. SARIF contains no source hashes. The opt-in stdio
tool receives no paths or flags from the agent. It checks reply shape,
operator policy, status and missing coverage before returning evidence.

## Verification and rollback

Run `make check-app-store` on a Mac with the iPhoneOS SDK. The extra test
compiles fixed Objective-C source and compares the same unsigned executable
in two plist configurations. The other fixtures contain inert bytes and
dummy signature records. No credential or actual signing operation is
required. Run `make check-mcp` and the Apple and Swift image regressions.
To roll back, remove the opt-in MCP flags and use the prior CLI and server.
No artifact or repository migration is required.
