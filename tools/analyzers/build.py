"""Build the optional scanner image from a minimal, operator-owned context."""

import argparse
import hashlib
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile


HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parents[1] / "fixtures" / "analyzers"
# GitHub release asset SHA-256 digests, in Gitleaks / OSV order.
DIGESTS = {
    "arm64": (
        "e4a487ee7ccd7d3a7f7ec08657610aa3606637dab924210b3aee62570fb4b080",
        "983d22fbad9724514e3fcc6acc83b5fa64c5ffa6b0d9f510028f22c1b223ff81",
    ),
    "amd64": (
        "551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb",
        "fb7dab19a8bd9bbe5c3189f09d4b7ee1820c9553a23bac202648a56efd2f6ee8",
    ),
}


def download(url, dest, digest):
    subprocess.run(["curl", "-q", "--proto", "=https", "-fsSL", "--retry", "2",
                    "-o", str(dest), url], check=True)
    if hashlib.sha256(dest.read_bytes()).hexdigest() != digest:
        raise SystemExit(f"Unexpected digest for {dest.name}")


def build(tmp, args):
    context = tmp / "context"
    db = context / "db" / "osv-scalibr"
    db.mkdir(parents=True)
    arch = {"aarch64": "arm64", "x86_64": "amd64"}.get(platform.machine(), platform.machine())
    if arch not in DIGESTS:
        raise SystemExit("Expected an arm64 or amd64 host")
    leaks_hash, osv_hash = DIGESTS[arch]
    if not args.swift:
        suffix = "x64" if arch == "amd64" else arch
        download("https://github.com/gitleaks/gitleaks/releases/download/v8.30.1/"
                 f"gitleaks_8.30.1_linux_{suffix}.tar.gz", tmp / "leaks.tgz", leaks_hash)
        with tarfile.open(tmp / "leaks.tgz") as archive:
            (context / "gitleaks").write_bytes(archive.extractfile("gitleaks").read())
    download("https://github.com/google/osv-scanner/releases/download/v2.7.1/"
             f"osv-scanner_linux_{arch}", context / "osv-scanner", osv_hash)
    recipe = "Swift.Dockerfile" if args.swift else "Dockerfile"
    shutil.copyfile(HERE / recipe, context / "Dockerfile")
    if args.swift:
        for helper in ("apple.swift", "apple.py", "test_apple.py"):
            shutil.copyfile(HERE / helper, context / helper)
    else:
        policy = FIXTURES if args.fixture else HERE
        shutil.copyfile(args.rules or policy / "semgrep.yml", context / "semgrep.yml")
        shutil.copyfile(policy / "gitleaks.toml", context / "gitleaks.toml")
    if args.fixture:
        ecosystem = "SwiftURL" if args.swift else "npm"
        fixtures = FIXTURES.parent / "swift-sample" / "Reports" if args.swift else FIXTURES
        (db / ecosystem).mkdir()
        with zipfile.ZipFile(db / ecosystem / "all.zip", "w") as archive:
            archive.write(fixtures / "advisory.json", "TEST-SWIFT-1.json" if args.swift else "TEST-ADVISORY-1.json")
        print("Fixture policy and synthetic advisory only. Do not use for project scans.",
              file=sys.stderr)
    elif args.database:
        for path in (args.database / "osv-scalibr").glob("*/all.zip"):
            if path.resolve().is_relative_to(args.database.resolve()) and path.is_file():
                dest = db / path.parent.name
                dest.mkdir()
                shutil.copyfile(path, dest / "all.zip")
        if not any(db.iterdir()):
            raise SystemExit("Expected osv-scalibr/<ecosystem>/all.zip in the cache")
    subprocess.run(["docker", "build", "--platform", f"linux/{arch}", "--network=none",
                    "--iidfile", str(tmp / "id"), str(context)], check=True,
                   stdout=sys.stderr)
    print((tmp / "id").read_text().strip())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--fixture", action="store_true", help="use synthetic test policy only")
    source.add_argument("--database", type=Path, help="trusted local OSV cache directory")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--swift", action="store_true", help="build an Apple static, SwiftLint and OSV image")
    mode.add_argument("--rules", type=Path,
                        help="trusted local Semgrep rules file")
    with tempfile.TemporaryDirectory() as work:
        build(Path(work), parser.parse_args())
