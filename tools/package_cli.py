"""Rehearse the local CLI tarball. Never download, sign or publish an artifact."""

import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="retain the unsigned candidate in a new directory")
    args = parser.parse_args()
    if args.output:
        require(not command("git", "status", "--porcelain"), "retain packages only from a clean checkout")
        revision = command("git", "rev-parse", "HEAD")
    metadata = json.loads(command("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "alchemi-cli")
    host = next(line[6:] for line in command("rustc", "-Vv").splitlines() if line.startswith("host: "))
    binary = Path(metadata["target_directory"]) / "release" / "alchemi"
    # A previous build may be for a different revision with the same version.
    artifacts = subprocess.run(
        ["cargo", "build", "--locked", "--release", "--workspace", "--message-format=json-render-diagnostics"],
        cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True,
    ).stdout
    require(any(item.get("executable") == str(binary) for item in map(json.loads, artifacts.splitlines())),
            "expected the native Cargo release binary")
    files = {"alchemi": binary.read_bytes(), "LICENSE-MIT": (ROOT / "LICENSE-MIT").read_bytes(),
             "LICENSE-APACHE": (ROOT / "LICENSE-APACHE").read_bytes()}
    data = archive(files)
    rehearse(data, files, version)
    name = f"alchemi-{version}-{host}.tar.gz"
    record = f"{hashlib.sha256(data).hexdigest()}  {name}\n"
    if args.output:
        require(not command("git", "status", "--porcelain") and revision == command("git", "rev-parse", "HEAD"),
                "checkout changed during packaging")
        args.output.mkdir()
        (args.output / name).write_bytes(data)
        (args.output / "SHA256SUMS").write_text(record, encoding="utf-8")
        print(f"Candidate revision {revision}")
    print("Unsigned CLI package passed version, contents and scan exit checks.")
    print(record, end="")


if __name__ == "__main__":
    main()
