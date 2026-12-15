"""Fixed offline Rust stage. Keep all compiler and libtest prose in the guest."""
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys

ROOT = Path("/work")
BUILD = Path("/build")


def require(ok):
    if not ok:
        raise ValueError()


def capture(args, cwd=ROOT, limit=2 * 1024 * 1024):
    # The transport enforces one wall-clock deadline across the whole guest.
    with subprocess.Popen(args, cwd=cwd, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as child:
        data = child.stdout.read(limit + 1)
        if len(data) > limit:
            child.kill()
            raise ValueError()
        return child.wait(), data.decode("utf8").strip().splitlines()


def memory_sample():
    # Ignore shared ancestors, unbounded guests and systems without cgroup v2.
    try:
        if Path("/proc/self/cgroup").read_bytes() != b"0::/\n":
            return None
        root = Path("/sys/fs/cgroup")
        limit = int((root / "memory.max").read_bytes())
        if limit not in (2 << 30, 6 << 30):
            return None
        events = {}
        for line in (root / "memory.events.local").read_bytes().splitlines():
            key, value = line.split()
            if key in events or not value.isdigit():
                return None
            events[key] = int(value)
        return limit >> 20, events[b"oom"], events[b"oom_kill"]
    except (OSError, KeyError, ValueError):
        return None


def build_space():
    try:
        fs = os.statvfs(BUILD)
    except OSError:
        # A missing sample must not mask a memory event or stop compilation.
        return None
    capacity = fs.f_frsize * fs.f_blocks
    if (capacity not in (1 << 30, 3 << 30)
            or not 0 <= fs.f_bavail == fs.f_bfree <= fs.f_blocks):
        return None
    return capacity, fs.f_frsize * fs.f_bavail


class BuildFailed(Exception):
    pass


def compile_tests(args):
    initial = build_space()
    before = memory_sample()
    code, lines = capture(args)
    if code != 0:
        after = memory_sample()
        final = build_space()
        evidence = {}
        if (before and after and before[0] == after[0]
                and after[1] > before[1] and after[2] > before[2]):
            evidence["oomLimitMiB"] = before[0]
        # A failed command can clean up temporary files before we sample.
        # Report only observed pressure, never an inferred cause.
        if (initial and final and initial[0] == initial[1] == final[0]
                and final[1] * 100 <= final[0]):
            evidence["lowSpaceLimitMiB"] = final[0] >> 20
        raise BuildFailed(evidence)
    return lines


def build(request):
    files = request["files"]
    for name, body in files.items():
        path = ROOT / name
        require(path.resolve().is_relative_to(ROOT))
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("x", encoding="utf8") as out:
            out.write(body)
    if request["standalone"] is not None:
        source = request["standalone"]
        require(source in files)
        exe = BUILD / "unit"
        compile_tests(["rustc", "--edition=2024", "--test", "--crate-name",
                       "alchemi_unit", "-o", exe, ROOT / source])
        return {(source,): (exe, ROOT)}

    import tomllib
    cargo = ["cargo"]
    if sys.argv[1:] == ["lean"]:
        cargo.extend(["--config", "profile.test.opt-level=0",
                      "--config", 'profile.test.package."*".opt-level=0'])
    cargo.append("test")
    if sys.argv[1:] == ["release"]:
        cargo.append("--release")
    lines = compile_tests([*cargo, "--frozen", "--tests", "--no-run",
                           "--message-format=json", "--package", request["package"]])
    require(lines)
    artifacts = {}
    for line in lines:
        msg = json.loads(line)
        if msg["reason"] != "compiler-artifact" or not msg["profile"]["test"]:
            continue
        exe = Path(msg["executable"]).resolve(strict=True)
        manifest = Path(msg["manifest_path"]).resolve(strict=True)
        require(exe.is_relative_to(BUILD) and exe.is_file())
        original = files[str(manifest.relative_to(ROOT))]
        require(tomllib.loads(original)["package"]["name"] == request["package"])
        target = msg["target"]
        key = (str(manifest), target["name"], *target["kind"])
        require(key not in artifacts and len(artifacts) < 64)
        artifacts[key] = (exe, manifest.parent)
    require(msg["reason"] == "build-finished" and msg["success"] is True)
    return artifacts


def collect(exe, cwd, ignored=False):
    flags = ["--ignored"] if ignored else []
    code, lines = capture([exe, "--list", "--format=terse", *flags], cwd)
    require(code == 0 and all(line.endswith(": test") for line in lines))
    names = {line[:-6] for line in lines}
    require(len(names) == len(lines) and "" not in names)
    return names


def execute(exe, cwd, names, replay=False):
    flags = ["--include-ignored"] if replay else []
    code, lines = capture([exe, "--test-threads=1", "--format=pretty", "--color=never", *flags], cwd)
    count = len(names)
    require(len(lines) >= count + 2)
    require(lines[0] == f"running {count} test" + ("" if count == 1 else "s"))
    results = {}
    for row in lines[1:count + 1]:
        name, sep, status = row.partition(" ... ")
        require(sep and name.startswith("test "))
        name = name[5:].removesuffix(" - should panic")
        require(name in names and name not in results)
        if status.startswith("ignored, "):
            status = "ignored"
        require(status in ("ok", "ignored", "FAILED"))
        results[name] = status
    totals = list(results.values())
    passed, failed, ignored = (totals.count(s) for s in ("ok", "FAILED", "ignored"))
    require(code == (101 if failed else 0))
    verdict = "FAILED" if failed else "ok"
    summary = (f"test result: {verdict}. {passed} passed; {failed} failed; "
               f"{ignored} ignored; 0 measured; 0 filtered out; finished in ")
    require(lines[-1].startswith(summary) and re.fullmatch(r"[0-9]+\.[0-9]+s", lines[-1][len(summary):]))
    return results


def marker_exists(path):
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return False
    require(stat.S_ISDIR(mode))
    return True


def return_markers(count):
    require(type(count) is int and 1 <= count <= 128)
    outcomes = []
    for index in range(count):
        early, body = (marker_exists(Path(f"/tmp/alchemi-{kind}-{index}"))
                       for kind in ("return", "body"))
        require(early != body)
        outcomes.append(early)
    return outcomes


def signature(records):
    return hashlib.sha256(json.dumps(records, sort_keys=True).encode()).hexdigest()


def main():
    stage = "buildUnavailable"
    try:
        request = json.load(sys.stdin)
        artifacts = build(request)
        stage = "collectionUnavailable"
        require(artifacts)
        replay = request.get("checkIgnored") is True
        suites = {}
        control = []
        count = 0
        for key, (exe, cwd) in sorted(artifacts.items()):
            suites[key] = collect(exe, cwd)
            count += len(suites[key])
            require(count <= 10000)
            if replay:
                # The host accepts a replay only after two matching original
                # runs with ignored cases and zero failures. Reconstruct that
                # exact partition independently in each fresh guest.
                ignored = collect(exe, cwd, ignored=True)
                require(ignored <= suites[key])
                control.append([key, {n: "ignored" if n in ignored else "ok" for n in suites[key]}])
        stage = "executionUnavailable"
        outcomes = []
        totals = []
        for key, (exe, cwd) in sorted(artifacts.items()):
            statuses = execute(exe, cwd, suites[key], replay)
            outcomes.append([key, statuses])
            totals.extend(statuses.values())
        result = dict(stage="complete", harnesses=len(artifacts), passed=totals.count("ok"),
                      failed=totals.count("FAILED"), ignored=totals.count("ignored"),
                      signature=signature(outcomes))
        if replay:
            result["control"] = signature(control)
        if "returnProbe" in request:
            result["returns"] = return_markers(request["returnProbe"])
        return result
    except BuildFailed as error:
        return dict(stage="buildUnavailable", **error.args[0])
    except Exception:
        return dict(stage=stage)


if __name__ == "__main__":
    print(json.dumps(main()))
