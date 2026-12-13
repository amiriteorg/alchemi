"""Fixed entry point in a disposable, offline scanner image."""
import json
import os
from pathlib import Path
import subprocess
import sys


def require(condition):
    if not condition:
        raise SystemExit(2)


files = json.load(sys.stdin)
for name, data in files.items():
    path = Path(name)
    require(not path.is_absolute() and ".." not in path.parts)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as target:
        target.write(bytes.fromhex(data))

tool = sys.argv[1]
if tool == "gitleaks":
    command = ["/usr/local/bin/gitleaks", "dir", "--config", "/opt/alchemi/gitleaks.toml",
               "--ignore-gitleaks-allow", "--gitleaks-ignore-path", "/tmp",
               "--report-format", "json", "--report-path", "-", "--redact",
               "--exit-code", "23", "--no-banner", "--log-level", "error", "."]
elif tool == "semgrep":
    command = ["/usr/bin/semgrep", "scan", "--config", "/opt/alchemi/semgrep.yml",
               "--disable-version-check", "--disable-nosem", "--metrics=off", "--oss-only",
               "--no-git-ignore", "--no-rewrite-rule-ids", "--strict", "--jobs=1",
               "--max-target-bytes=2097152", "--json", "."]
elif tool == "osv":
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
if tool == "gitleaks":
    require(isinstance(report, list) and child.returncode == (23 if report else 0))
    require(not child.stderr)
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
