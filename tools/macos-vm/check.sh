#!/bin/sh
set -eu
cd "$(dirname "$0")"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
for target in Host WireTests; do
    xcrun swiftc -swift-version 6 -warnings-as-errors -O Wire.swift "$target.swift" -o "$scratch/$target"
done
for target in Guest BuildTests XcodeTests; do
    xcrun swiftc -swift-version 6 -warnings-as-errors -O Wire.swift SwiftBuild.swift SwiftDiagnostics.swift XcodeTest.swift "$target.swift" -o "$scratch/$target"
done
"$scratch/BuildTests"
"$scratch/XcodeTests"
"$scratch/WireTests"
cd "$scratch"
mkdir base work
for part in hardware.bin machine.bin auxiliary.bin disk.img; do
    printf '%s' "$part" > "base/$part"
done
first=$(./Host --identity "$scratch/base")
test "${#first}" = 71
for part in hardware.bin machine.bin auxiliary.bin disk.img; do
    printf 'x' >> "base/$part"
    next=$(./Host --identity "$scratch/base")
    test "$next" != "$first"
    first=$next
done
# No valid operating system or project code. Reject both a digest mismatch
# and the matching digest of a malformed VM before a VM can start.
for pin in sha256:incorrect "$first"; do
    result=0
    (cd work && ../Host "$scratch/base" "$pin" node </dev/null >../output) || result=$?
    test "$result" = 125
    test ! -s output
    test -z "$(ls -A work)"
done
test "$(./Host --identity "$scratch/base")" = "$first"
echo 'VM image identity and rejection checks passed'
