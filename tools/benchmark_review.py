"""Measure Git review wall time on a generated, packed TypeScript/Python repository."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess
import tempfile
import time


def fixture(root, groups, env, large=False):
    def git(*args):
        subprocess.run(["git", "-c", "core.hooksPath=/dev/null", *args],
                       cwd=root, env=env, check=True, stdout=subprocess.DEVNULL)

    git("init", "--quiet", "--template=", "--initial-branch=main")
    for group in range(groups):
        folder = root / "src" / str(group // 50)
        folder.mkdir(parents=True, exist_ok=True)
        module = f"item{group}"
        test = folder / f"{module}.test.ts"
        header = f'import * as api from "./{module}";\n'
        (folder / f"{module}.ts").write_text("".join(
            f"export function total{j}(n:number) {{ if (n < 0) throw new Error('invalid'); "
            f"return Math.round(n * {3*group+j}); }}\n" for j in range(16)))
        (folder / f"{module}.py").write_text("".join(
            f"def total{j}(n):\n    if n < 0:\n        raise ValueError('invalid')\n"
            f"    return round(n * {3*group+j+1})\n" for j in range(16)))
        test.write_text(header + "".join(
            f"test('total{j}', () => {{ expect(api.total{j}(1)).toBe({3*group+j+2}); }});\n"
            for j in range(16)))
    if large:
        # One generated file over the size that a single thread reads alone.
        (root / "src/large.ts").write_text("".join(
            f"export function size{j}(n: number) {{ return Math.round(n * {j}); }}\n"
            for j in range(6000)))
    git("add", "src")
    git("commit", "-qm", "base")
    test.write_text(header + 'test.only("changed", () => expect(api.total0(1)).toBe(0));\n')
    git("commit", "-qam", "head")
    git("gc", "--quiet")


def measure(binary, root, env):
    command = [binary, "review", ".", "--base", "HEAD^", "--head", "HEAD", "--format", "json"]
    with tempfile.TemporaryFile() as output:
        start = time.perf_counter_ns()
        with subprocess.Popen(command, cwd=root, env=env, stdout=output) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        output.seek(0)
        data = output.read()
    report = json.loads(data)
    if (child.returncode != 1 or report["verdict"] != "blocked" or report["unparsed"]
            or report["behavior"] != "unverified"
            or not any(f["rule"] == "alchemi.quality.focused-test" for f in report["findings"])):
        raise RuntimeError("Unexpected review outcome")
    rss = usage.ru_maxrss / (1024**2 if platform.system() == "Darwin" else 1024)
    return data, {"ms": round(elapsed, 2), "peakMiB": round(rss, 2)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--groups", type=int, default=500)
    parser.add_argument("--runs", type=int, default=21)
    parser.add_argument("--large", action="store_true", help="add one file over 256 KiB")
    args = parser.parse_args()
    if not 1 <= args.groups <= 6000 or not 5 <= args.runs <= 200:
        parser.error("Use 1–6000 groups and 5–200 runs.")
    env = {"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    for role in ["AUTHOR", "COMMITTER"]:
        env.update({f"GIT_{role}_NAME": "Fixture", f"GIT_{role}_EMAIL": "test@example.invalid",
                    f"GIT_{role}_DATE": "2025-01-01T00:00:00Z"})
    binaries = {"baseline": args.baseline.resolve(), "candidate": args.candidate.resolve()}
    result = {"system": platform.system(), "machine": platform.machine(), "files": args.groups*3 + args.large,
              "git": subprocess.check_output(["git", "--version"], env=env, text=True).strip()}
    rng = random.Random(220)
    expected = None
    samples = {name: [] for name in binaries}
    with tempfile.TemporaryDirectory() as temp:
        fixture(Path(temp), args.groups, env, args.large)
        for iteration in range(args.runs + 1):
            order = list(binaries)
            rng.shuffle(order)
            for name in order:
                data, sample = measure(binaries[name], temp, env)
                if expected is None:
                    expected = data
                if data != expected:
                    raise RuntimeError("Review JSON differs across runs")
                if iteration:
                    samples[name].append(sample)
    result["reportSha256"] = hashlib.sha256(expected).hexdigest()
    for name, rows in samples.items():
        times = sorted(row["ms"] for row in rows)
        result[name] = {"p50Ms": statistics.median(times), "p95Ms": times[math.ceil(.95*len(times))-1],
                        "stdevMs": round(statistics.stdev(times), 2),
                        "maxMiB": max(row["peakMiB"] for row in rows), "samples": rows}
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
