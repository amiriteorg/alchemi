"""Compare gate runs that each read the base with runs that share it through a server.

One round decides on every part and on the merged branch. It runs three times on a
generated repository: without a server, through a new server one after another, and
through a new server all at once. The time of a server includes its start."""
import argparse
import concurrent.futures
import json
import os
from pathlib import Path
import platform
import random
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import benchmark_review

MIB = 1024 ** 2


def fixture(root, groups, parts, env):
    """The project of the review benchmark, one branch per part and their merge."""
    def git(*args):
        subprocess.run(["git", "-c", "core.hooksPath=/dev/null", *args], cwd=root, env=env,
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    benchmark_review.fixture(root, groups, env)
    git("tag", "base", "HEAD^")
    for part in range(parts):
        git("checkout", "-qb", f"part-{part}", "base")
        module = root / "src" / str(part // 50) / f"item{part}.ts"
        module.write_text(module.read_text() + "export function save() { try { send(); } catch {} }\n")
        (module.parent / f"part{part}.ts").write_text(f"import './item{part}';\n")
        git("add", "src")
        git("commit", "-qm", f"part {part}")
    git("checkout", "-qb", "whole", "base")
    for part in range(parts):
        git("merge", "-q", "--no-ff", "-m", "merge", f"part-{part}")
    git("gc", "--quiet")


def questions(parts):
    """What a pipeline asks: one decision per part, then one about the whole."""
    listed = [flag for part in range(parts) for flag in ("--origin", f"{part}=part-{part}")]
    single = [["--head", f"part-{part}", "--owner", str(part)] for part in range(parts)]
    return [*single, ["--head", "whole", "--owner", "whole", *listed]]


def decide(binary, root, env, question, socket=None):
    command = [binary, "gate", ".", "--base", "base", "--format", "json", *question]
    if socket:
        command += ["--server", socket]
    start = time.perf_counter_ns()
    run = subprocess.run(command, cwd=root, env=env, capture_output=True)
    elapsed = (time.perf_counter_ns() - start) / 1e6
    # A server that was not used, or a decision without a finding, measures nothing.
    if run.returncode != 1 or run.stderr or not json.loads(run.stdout)["tasks"]:
        raise RuntimeError("Unexpected gate outcome")
    return run.stdout, elapsed


class Server:
    def __init__(self, binary, env, memory):
        self.folder = tempfile.TemporaryDirectory()
        self.socket = os.path.join(self.folder.name, "own", "s")
        self.command = [binary, "serve", "--socket", self.socket]
        self.env = env
        self.child = subprocess.Popen([*self.command, "--memory-mib", str(memory)], env=env,
                                      stderr=subprocess.PIPE)
        if b"listening" not in self.child.stderr.readline():
            raise RuntimeError("The server did not start")

    def stop(self):
        """End it and return what its index and the whole process held at most."""
        status = subprocess.run([*self.command, "--status"], env=self.env, check=True, capture_output=True)
        self.child.terminate()
        _, _, usage = os.wait4(self.child.pid, 0)
        self.child.returncode = 0
        self.child.stderr.close()
        self.folder.cleanup()
        return json.loads(status.stdout)["index"], usage.ru_maxrss * (1 if platform.system() == "Darwin" else 1024)


def round_of(mode, binary, root, env, parts, memory):
    """All decisions of one round and one row of measurements."""
    asked = questions(parts)
    if mode == "alone":
        runs = [decide(binary, root, env, question) for question in asked]
        times = [elapsed for _, elapsed in runs]
        return [out for out, _ in runs], {"partsMs": round(sum(times[:-1]), 2), "wholeMs": round(times[-1], 2)}
    start = time.perf_counter_ns()
    server = Server(binary, env, memory)
    try:
        threads = len(asked) if mode == "atOnce" else 1
        with concurrent.futures.ThreadPoolExecutor(threads) as pool:
            runs = list(pool.map(lambda question: decide(binary, root, env, question, server.socket), asked))
        elapsed = (time.perf_counter_ns() - start) / 1e6
    finally:
        index, peak = server.stop()
    if (index["misses"], index["hits"]) != (1, parts) or index["peakBytes"] > index["capBytes"]:
        raise RuntimeError("The server did not share one base within its limit")
    return [out for out, _ in runs], {"ms": round(elapsed, 2), "indexMiB": round(index["peakBytes"] / MIB, 2),
                                      "processMiB": round(peak / MIB, 2)}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--groups", type=int, default=1000)
    parser.add_argument("--parts", type=int, default=5)
    parser.add_argument("--runs", type=int, default=11)
    parser.add_argument("--memory-mib", type=int, default=1024)
    args = parser.parse_args()
    if not args.parts < args.groups <= 6000 or not 1 <= args.parts <= 40 or not 5 <= args.runs <= 200:
        parser.error("Use up to 6000 groups, 1–40 parts and 5–200 runs.")
    env = {"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    for role in ["AUTHOR", "COMMITTER"]:
        env.update({f"GIT_{role}_NAME": "Fixture", f"GIT_{role}_EMAIL": "test@example.invalid",
                    f"GIT_{role}_DATE": "2025-01-01T00:00:00Z"})
    binary = args.binary.resolve()
    result = {"system": platform.system(), "machine": platform.machine(), "files": args.groups * 3,
              "parts": args.parts, "capMiB": args.memory_mib,
              "git": subprocess.check_output(["git", "--version"], env=env, text=True).strip()}
    rng = random.Random(236)
    expected = None
    samples = {mode: [] for mode in ["alone", "oneByOne", "atOnce"]}
    with tempfile.TemporaryDirectory() as temp:
        fixture(Path(temp), args.groups, args.parts, env)
        for iteration in range(args.runs + 1):
            order = list(samples)
            rng.shuffle(order)
            for mode in order:
                decisions, row = round_of(mode, binary, temp, env, args.parts, args.memory_mib)
                expected = expected or decisions
                if decisions != expected:
                    raise RuntimeError("Decisions differ between runs")
                if iteration:
                    samples[mode].append(row)
    for mode, rows in samples.items():
        result[mode] = {name: {"p50": round(statistics.median(row[name] for row in rows), 2),
                               "max": max(row[name] for row in rows)} for name in rows[0]}
        result[mode]["samples"] = rows
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
