"""Fixed entry point in a disposable, offline scanner image."""
import json
import os
import re
from pathlib import Path
import subprocess
import sys


def require(condition):
    if not condition:
        raise SystemExit(2)


def align_swift_urls(locks):
    # OSV-Scanner 2.7.1 does case-sensitive lookups even for GitHub URLs.
    # Only adjust the disposable copy and only when the cache is unambiguous.
    import zipfile
    cache = Path(os.environ["OSV_SCANNER_LOCAL_DB_CACHE_DIRECTORY"])
    aliases = {}
    with zipfile.ZipFile(cache / "osv-scalibr/SwiftURL/all.zip") as archive:
        for entry in archive.infolist():
            if entry.is_dir():
                continue
            for affected in json.loads(archive.read(entry)).get("affected", []):
                package = affected.get("package", {})
                if package.get("ecosystem") == "SwiftURL":
                    name = package["name"]
                    if name.isascii() and name.lower().startswith("github.com/"):
                        aliases.setdefault(name.lower(), set()).add(name)
    for path in locks:
        lock = json.loads(path.read_bytes())
        changed = False
        for pin in lock["pins"]:
            url = pin["location"]
            if not url.startswith("https://") or not url.isascii():
                continue
            name = url.removeprefix("https://").removesuffix(".git")
            matches = aliases.get(name.lower(), set())
            require(len(matches) <= 1)
            if matches and name not in matches:
                pin["location"] = "https://" + next(iter(matches)) + ".git"
                changed = True
        if changed:
            path.write_text(json.dumps(lock), encoding="utf-8")


files = json.load(sys.stdin)
for name, data in files.items():
    path = Path(name)
    require(not path.is_absolute() and ".." not in path.parts)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as target:
        target.write(bytes.fromhex(data))

tool = sys.argv[1]
if tool == "apple":
    command = [sys.executable, "-I", "-B", "/opt/alchemi/apple.py"]
elif tool == "gitleaks":
    command = ["/usr/local/bin/gitleaks", "dir", "--config", "/opt/alchemi/gitleaks.toml",
               "--ignore-gitleaks-allow", "--gitleaks-ignore-path", "/tmp",
               "--report-format", "json", "--report-path", "-", "--redact",
               "--exit-code", "23", "--no-banner", "--log-level", "error", "."]
elif tool == "semgrep":
    command = ["/usr/bin/semgrep", "scan", "--config", "/opt/alchemi/semgrep.yml",
               "--disable-version-check", "--disable-nosem", "--metrics=off", "--oss-only",
               "--no-git-ignore", "--no-rewrite-rule-ids", "--strict", "--jobs=1",
               "--max-target-bytes=2097152", "--json", "."]
elif tool == "swiftlint":
    command = ["/usr/bin/swiftlint", "lint", "--quiet", "--reporter", "json", "--no-cache",
               "--disable-sourcekit", "--only-rule", "force_cast", "--only-rule", "force_try",
               "--only-rule", "force_unwrapping"]
    for name in files:
        source = Path(name).read_text(encoding="utf-8")
        require(not re.search(r"swiftlint:\s*(disable|enable)", source))
        command.append("./" + name)
elif tool == "osv":
    locks = [Path(name) for name in files if Path(name).name == "Package.resolved"]
    if locks:
        align_swift_urls(locks)
    command = ["/usr/local/bin/osv-scanner", "scan", "source", "--offline",
               "--format", "json", "--all-packages", "--verbosity", "error"]
    command.extend("--lockfile=./" + name for name in files)
else:
    raise SystemExit(2)

# Do not forward scanner diagnostics. A missing database can still emit valid JSON.
child = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, timeout=50,
                       env={**os.environ, "PYTHONSAFEPATH": "1"})
require(len(child.stdout) <= 2 * 1024 * 1024)
report = json.loads(child.stdout)
if tool == "apple":
    require(child.returncode == 0 and not child.stderr and isinstance(report, list))
elif tool == "gitleaks":
    require(isinstance(report, list) and child.returncode == (23 if report else 0))
    require(not child.stderr)
elif tool == "swiftlint":
    require(isinstance(report, list) and not child.stderr)
    require(child.returncode == (2 if any(v["severity"] == "Error" for v in report) else 0))
elif tool == "semgrep":
    require(child.returncode == 0 and not report["errors"] and not report.get("skipped_rules"))
    scanned = set(report["paths"]["scanned"])
    require(scanned and scanned.issubset(files))
else:
    require(not child.stderr)
    sources = report["results"]
    require({str(Path(s["source"]["path"]).relative_to("/work")) for s in sources} == set(files))
    require(all(s["packages"] for s in sources))
    found = any(p.get("vulnerabilities") for s in sources for p in s["packages"])
    require(child.returncode == (1 if found else 0))
sys.stdout.buffer.write(child.stdout)
