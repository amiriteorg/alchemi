"""Rehearse the local CLI tarball. Never download, sign or publish an artifact."""

import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def command(*args, cwd=ROOT, expected=0):
    result = subprocess.run(args, cwd=cwd, capture_output=True, timeout=60, text=True)
    require(result.returncode == expected,
            f"{args[0]} returned {result.returncode}, expected {expected}")
    return result.stdout.strip()


def check_static(data):
    """A program that names no interpreter and no library starts in any image."""
    require(data[:6] == b"\x7fELF\x02\x01", "expected a 64-bit Linux program")
    segments, = struct.unpack_from("<Q", data, 32)
    size, count = struct.unpack_from("<HH", data, 54)
    for number in range(count):
        kind, _, start, _, _, length = struct.unpack_from("<IIQQQQ", data, segments + number * size)
        require(kind != 3, "the program needs an interpreter")
        if kind != 2:
            continue
        for at in range(start, start + length, 16):
            tag, _ = struct.unpack_from("<QQ", data, at)
            if tag == 0:
                break
            require(tag != 1, "the program needs a library")


def archive(files):
    # Strip host names, paths, timestamps and umask from the package.
    data = io.BytesIO()
    with gzip.GzipFile(fileobj=data, mode="wb", mtime=0) as compressed:
        with tarfile.open(fileobj=compressed, mode="w") as tar:
            for name, content in files.items():
                entry = tarfile.TarInfo(name)
                entry.mode = 0o755 if name == "alchemi" else 0o644
                entry.size = len(content)
                tar.addfile(entry, io.BytesIO(content))
    return data.getvalue()


def rehearse(data, files, version):
    # Only open bytes built in this invocation. Extract the fixed allowlist.
    with tempfile.TemporaryDirectory(prefix="alchemi-package-") as directory:
        root = Path(directory)
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
            require(tar.getnames() == list(files), "unexpected archive members")
            for item in tar:
                require(item.isfile(), "nonregular member")
                content = tar.extractfile(item).read()
                require(content == files[item.name], "packaged bytes changed")
                path = root / item.name
                path.write_bytes(content)
                path.chmod(item.mode)

        cli = root / "alchemi"
        require(command(cli, "--version", cwd=root) == f"alchemi-cli {version}",
                "binary and workspace versions disagree")
        project = root / "sample"
        project.mkdir()
        source = project / "avatar.tsx"
        source.write_text('export const Avatar = () => <img alt="" />;\n', encoding="utf-8")
        require(json.loads(command(cli, "scan", project, cwd=root)) == [], "clean scan failed")
        source.write_bytes((ROOT / "fixtures/profile/avatar.tsx").read_bytes())
        result = json.loads(command(cli, "scan", project, cwd=root, expected=1))
        require(len(result) == 1 and result[0]["ruleId"] == "alchemi.accessibility.img-alt"
                and result[0]["location"]["file"] == source.name
                and result[0]["location"]["startLine"] == 3, "unexpected profile diagnostics")
        source.write_text("export const broken = ;", encoding="utf-8")
        command(cli, "scan", project, cwd=root, expected=2)


def check_sbom(packages, bom, version):
    """Match the pinned converter's component IDs and graph to the embedded data."""
    root = bom["metadata"]["component"]
    items = [root, *bom["components"]]
    require(bom["bomFormat"] == "CycloneDX" and bom["specVersion"] == "1.3"
            and len(items) == len(packages) == len(bom["dependencies"]),
            "incomplete CycloneDX inventory")
    roots = [str(n) for n, pkg in enumerate(packages) if pkg.get("root")]
    require(roots == [root["bom-ref"]] and root["type"] == "application"
            and (root["name"], root["version"]) == ("alchemi-cli", version),
            "unexpected SBOM root")
    expected = {str(n): (pkg["name"], pkg["version"]) for n, pkg in enumerate(packages)}
    actual = {item["bom-ref"]: (item["name"], item["version"]) for item in items}
    require(expected == actual, "SBOM component mismatch")
    edges = {str(n): sorted(map(str, pkg.get("dependencies", []))) for n, pkg in enumerate(packages)}
    require(all(ref in expected for refs in edges.values() for ref in refs)
            and edges == {item["ref"]: sorted(item.get("dependsOn", [])) for item in bom["dependencies"]},
            "SBOM dependency mismatch")


def archive_sbom(data, version, static=False):
    with tempfile.TemporaryDirectory(prefix="alchemi-sbom-") as directory:
        cli = Path(directory) / "alchemi"
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
            cli.write_bytes(tar.extractfile("alchemi").read())
        packages = json.loads(command("rust-audit-info", cli))["packages"]
        encoded = command("auditable2cdx", cli)
        bom = json.loads(encoded)
        check_sbom(packages, bom, version)
        print(f"Matched {len(packages)} embedded Rust packages including the CLI.")
        if static:
            # Nobody signs this program itself later on, so its bytes are final.
            program = hashlib.sha256(cli.read_bytes()).hexdigest()
            bom["metadata"]["component"]["hashes"] = [{"alg": "SHA-256", "content": program}]
            encoded = json.dumps(bom, indent=2) + "\n"
        return encoded.encode("utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="retain the unsigned candidate in a new directory")
    parser.add_argument("--auditable", action="store_true", help="build separately with embedded Rust dependencies and require a matching CycloneDX SBOM")
    parser.add_argument("--static", action="store_true", help="on Linux, build the program for images of virtual machines, which needs no system library")
    args = parser.parse_args()
    if args.auditable and not args.output:
        parser.error("--auditable requires --output")
    if args.output:
        require(not command("git", "status", "--porcelain"), "retain packages only from a clean checkout")
        revision = command("git", "rev-parse", "HEAD")
    metadata = json.loads(command("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "alchemi-cli")
    host = next(line[6:] for line in command("rustc", "-Vv").splitlines() if line.startswith("host: "))
    if args.static:
        require("-linux-" in host, "build the static program on Linux")
        host = host.replace("-gnu", "-musl")
    target = Path(metadata["target_directory"])
    build = ["cargo", "build"]
    if args.auditable:
        target = target / "auditable-build"
        build = ["cargo", "auditable", "build", "--target-dir", str(target)]
    binary = target / "release" / "alchemi"
    if args.static:
        build += ["--target", host]
        binary = target / host / "release" / "alchemi"
    # A previous build may be for a different revision with the same version.
    artifacts = subprocess.run(
        [*build, "--locked", "--release", "--workspace", "--message-format=json-render-diagnostics"],
        cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True,
    ).stdout
    require(any(item.get("executable") == str(binary) for item in map(json.loads, artifacts.splitlines())),
            "expected the Cargo release binary")
    program = binary.read_bytes()
    if args.static:
        check_static(program)
    files = {"alchemi": program, "LICENSE-MIT": (ROOT / "LICENSE-MIT").read_bytes(),
             "LICENSE-APACHE": (ROOT / "LICENSE-APACHE").read_bytes()}
    data = archive(files)
    rehearse(data, files, version)
    name = f"alchemi-{version}-{host}.tar.gz"
    record = f"{hashlib.sha256(data).hexdigest()}  {name}\n"
    if args.auditable:
        sbom_name = f"alchemi-{version}-{host}.cdx.json"
        sbom = archive_sbom(data, version, args.static)
        record += f"{hashlib.sha256(sbom).hexdigest()}  {sbom_name}\n"
    if args.output:
        require(not command("git", "status", "--porcelain") and revision == command("git", "rev-parse", "HEAD"),
                "checkout changed during packaging")
        args.output.mkdir()
        (args.output / name).write_bytes(data)
        if args.auditable:
            (args.output / sbom_name).write_bytes(sbom)
        (args.output / "SHA256SUMS").write_text(record, encoding="utf-8")
        print(f"Candidate revision {revision}")
    print("Unsigned CLI package passed version, contents and scan exit checks.")
    print(record, end="")


if __name__ == "__main__":
    main()
