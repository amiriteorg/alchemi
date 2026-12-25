# ADR 0250 — Put a verified program into a machine's image

A machine for one project starts from an image. If Alchemi should check the work
in there, the image has to hold it. The archive for Ubuntu needs Ubuntu's C
library and doesn't start on Alpine or an older Debian. And once a program is in
an image, nobody can see which release it came from, or what else is in there.

## Decision

**A static program for each Linux release.** `package_cli.py --static` builds
Alchemi against musl. It refuses a program that names an interpreter or a
library, so the result starts in any image of its architecture. The package list
of this build names the digest of the program itself.

**A builder that only reads and writes files.**
[`vm_template.py`](../../tools/vm_template.py) takes a saved image and a
release, both by the digests that the operator expects. It adds one layer with
the program and its licenses, and saves the new image next to an inventory. It
starts no container, runs nothing from the image and needs no network. The same
inputs give the same bytes, so somebody else can repeat a build and compare the
digest.

**It refuses what doesn't fit.** A release whose checksums, archive or package
list changed. A program for another processor. A base with other content than
its digests say. An image in which somebody other than root could replace the
program, or in which another `alchemi` comes first on the PATH.

**The digest of the image does the work afterwards.** Machines start from
`name@sha256:…`, and the engine compares every layer with it. A changed program
is another image and doesn't start under this name. `vm_template.py check` says
why: it compares a saved image with that digest, with its inventory and with the
release, and names each file and package that differs. Its exit code is 1 only
for such a difference. Damaged files end with 2, wherever they are damaged.

**The inventory covers everything in the image.** It is a CycloneDX document
with the packages of Alpine, Debian, npm and Python, with Alchemi and its Rust
packages, and with the digest, mode and owner of every file. A file that belongs
to no known package is marked, and the build prints their number.

## Alternatives

- A Dockerfile with a `COPY` line. It needs an engine, and its result has a new
  digest each time, so nobody can compare two builds.
- Build Alchemi inside the image. That needs a compiler and a network in there,
  or a cache of sources that nobody checks.
- Take the inventory from Syft or Trivy. Both know more kinds of packages. They
  would be one more program to pin and to trust, and neither compares the
  program with Alchemi's release. An operator can run them on the same archive.
- Compare the program each time a machine starts. The digest of the image covers
  it already, and a program that was replaced could lie about itself.

## Limits

A checksum shows that these are the bytes that somebody else saw. It doesn't
show who built them. The [signing workflow](0215-release-signing.md) covers the
archives for Ubuntu and macOS. A static archive needs its owner's decision
first.

Names and versions of packages come from the databases in the image. Whoever
builds the base can write anything there. The digests of the files are measured.
The inventory also names the base that the build was given. An image doesn't
show that later, so `check` can't confirm it.

The checks around the program only cover `/usr/local/bin/alchemi` itself.
Whoever works in the machine can still put another `alchemi` on their own PATH.
Start checks with the full path.

Layers with zstd are refused, since Python 3.9 can't read them. Capabilities and
other extended attributes only count for the digest of the image. If a package
manager links its manifests to a store outside of `node_modules`, their packages
are missing and their files count as unknown. Nobody looks up vulnerabilities.

## Verification and rollback

Run `make check-package`. It tests the builder with made-up images, among them
changed layers, links, removed files, wrong owners and other processors. Then
build a template from a static release and an image from
[this recipe](../../tools/enclosure.Dockerfile), and run `make check-enclosure`
with it, without `ALCHEMI_LINUX_BINARY`. The tests then use the program that the
image holds.

To roll back, start the machines from the earlier image. Its digest still names
the same bytes.

## Local measurement

On 25 December 2026, on an Apple M5 Pro. The static release was built for ARM64
in a container, and for x86-64 with a cross compiler there. Both programs passed
the release tool's checks. The one for x86-64 only ran under emulation.

| Image | Files | From no package | Packages | Build | Check |
| --- | ---: | ---: | ---: | ---: | ---: |
| `python:3.13-alpine` | 2,986 | 1,047 | 30 | 1.1 s | 0.6 s |
| [The recipe](../../tools/enclosure.Dockerfile) with Node, Python and Chromium | 10,533 | 1,976 | 426 | 7.3 s | 3.6 s |

Python 3.9 on macOS and Python 3.14 on Linux wrote the same bytes. Docker
29.10.1 gave the loaded image the digest that the builder had computed. The
official schema of CycloneDX 1.5 accepts the inventories.

A virtual machine of Apple's `container` started from the second image and gave
back the program's digest, that of the release, after 0.8 to 1.0 seconds. All
twelve tests of `make check-enclosure` passed with the program in that image, in
Docker and in such machines. A run on Kata with Cloud Hypervisor is still open.

For a trial, the program was changed in a container and saved under the old
name. The pinned digest then started nothing, and `check` named the program.
With one bit of it changed in the archive, Docker and Apple's tool could not
unpack the image, and `check` refused to read it. Then each byte of a small
made-up image and of its inventory lost or gained one bit, one at a time.
Nothing that `check` still accepted could change what a machine gets: padding,
names, and the digest of the base.
