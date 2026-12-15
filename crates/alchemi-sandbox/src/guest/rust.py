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


def compiler_label(pages, command):
    # Linux statm reports resident pages, including shared pages. Keep the
    # threshold fixed at half the check budget. Ignore truncated arguments.
    if int(pages) * os.sysconf("SC_PAGE_SIZE") < 3 << 30:
        return None
    args = command.split(b"\0")
    if (len(args) >= 4 and args[0].split(b"/")[-1] == b"rustc"
            and args[1] == b"--crate-name" and re.fullmatch(rb"[A-Za-z0-9_]{1,64}", args[2])):
        return args[2]
    return None


def compiler_package(packages, labels):
    if len(labels) != 1:
        return None
    label = next(iter(labels)).decode("ascii")
    matches = [i for i, pkg in enumerate(packages) if pkg["name"].replace("-", "_") == label]
    if len(matches) == 1 and packages[matches[0]].get("source", "").startswith(("git+", "registry+")):
        return matches[0]
    return None


def large_compilers():
    # Only the disposable guest PID namespace is visible. A build may
    # influence these observations. Never forward a command or a PID.
    try:
        current = int(Path("/sys/fs/cgroup/memory.current").read_bytes())
    except (OSError, ValueError):
        return set()
    if current * 100 < 95 * (6 << 30):
        return set()
    labels = set()
    for proc in Path("/proc").glob("[0-9]*"):
        try:
            if (proc / "comm").read_bytes() != b"rustc\n":
                continue
            pages = (proc / "statm").read_bytes().split()[1]
            with (proc / "cmdline").open("rb") as f:
                label = compiler_label(pages, f.read(4096))
            if label:
                labels.add(label)
        except (OSError, ValueError, IndexError):
            continue
    return labels


def sample_compilers(stop, labels, before):
    # A previous dependency can finish successfully even near the cap.
    # Retain only the last four polls before a kill or Cargo completion.
    from collections import deque
    recent = deque(maxlen=4)
    while not stop.wait(0.5):
        reading = memory_sample()
        if not reading or reading[0] != before[0]:
            return
        if reading[2] > before[2]:
            break
        recent.append(large_compilers())
    labels.update(*recent)


def check_capture(args, labels, before):
    if not before or before[0] != 6144:
        return capture(args)
    import threading
    stop = threading.Event()
    sampler = threading.Thread(target=sample_compilers, args=(stop, labels, before), daemon=True)
    try:
        sampler.start()
    except RuntimeError:
        return capture(args)
    try:
        return capture(args)
    finally:
        stop.set()
        sampler.join()


def compile_tests(args, check=None):
    initial = build_space()
    before = memory_sample()
    labels = set()
    code, lines = check_capture(args, labels, before) if check is not None else capture(args)
    if code != 0:
        after = memory_sample()
        final = build_space()
        evidence = {}
        if (before and after and before[0] == after[0]
                and after[1] > before[1] and after[2] > before[2]):
            evidence["oomLimitMiB"] = before[0]
            if labels and check is not None:
                try:
                    import tomllib
                    packages = tomllib.loads(check["files"]["Cargo.lock"])["package"]
                    index = compiler_package(packages, labels)
                    if index is not None:
                        evidence["compilerPackage"] = index
                except (ImportError, KeyError, TypeError, AttributeError, ValueError, RecursionError):
                    pass  # Lost attribution must never hide the observed memory kill.
        # A failed command can clean up temporary files before we sample.
        # Report only observed pressure, never an inferred cause.
        if (initial and final and initial[0] == initial[1] == final[0]
                and final[1] * 100 <= final[0]):
            evidence["lowSpaceLimitMiB"] = final[0] >> 20
        if check is None or evidence:
            raise BuildFailed(evidence)
    if check is not None:
        return checked_targets(check, code, lines)
    return lines


def unreadable_source(msg, lock):
    """Match only the compiler target under the image's read-only Cargo registry."""
    import tomllib
    root = Path(os.environ["CARGO_HOME"]) / "registry" / "src"
    manifest = Path(msg["manifest_path"])
    source = Path(msg["target"]["src_path"])
    require(root.is_absolute() and manifest.name == "Cargo.toml")
    require(len(manifest.relative_to(root).parts) == 3 and manifest.resolve(strict=True) == manifest)
    require(source.is_relative_to(manifest.parent) and source.suffix == ".rs")
    require(source.resolve(strict=True) == source and source.is_file() and not os.access(source, os.R_OK))
    # Return only the one-based package header location. The host checks
    # the canonical lock record and derives the identity from pinned bytes.
    lines = lock.splitlines()
    matches = []
    for i, line in enumerate(lines):
        if line == "[[package]]" and i + 4 < len(lines) and lines[i + 3].startswith('source = "registry+'):
            pkg = tomllib.loads("\n".join(lines[i:i + 5]))["package"][0]
            if pkg["name"] + "-" + pkg["version"] == manifest.parent.name:
                matches.append(i + 1)
    require(len(matches) == 1)
    return matches[0]


def error_locations(msg, files, indexes):
    # Return only indexes into the immutable input, never a guest-selected path.
    message = msg["message"]
    code = (message.get("code") or {}).get("code", "")
    require(code == "" or re.fullmatch(r"E[0-9]{4}", code))
    primary = [span for span in message["spans"] if span["is_primary"] is True]
    require(primary and Path(msg["manifest_path"]).is_relative_to(ROOT))
    for span in primary:
        file = str((ROOT / span["file_name"]).relative_to(ROOT))
        line = span["line_start"]
        require(file.endswith(".rs") and file in files and type(line) is int and line > 0)
        yield indexes[file], line, code


def checked_targets(request, code, lines):
    """Only keep bounded locations. Compiler messages never leave this process."""
    import tomllib
    files = request["files"]
    indexes = {path: i for i, path in enumerate(sorted(files))}
    targets, errors, unreadable = set(), set(), set()
    require(lines and code in (0, 101))
    last = json.loads(lines[-1])
    require(last["reason"] == "build-finished" and last["success"] is (code == 0))
    for line in lines[:-1]:
        msg = json.loads(line)
        kind = msg["reason"]
        require(kind in ("build-script-executed", "compiler-artifact", "compiler-message"))
        if kind == "compiler-message" and msg["message"]["level"] == "error":
            require(code == 101)
            if Path(msg["manifest_path"]).is_relative_to(ROOT):
                errors.update(error_locations(msg, files, indexes))
            else:
                unreadable.add(unreadable_source(msg, files["Cargo.lock"]))
            require(len(errors) <= 64)
        if kind != "compiler-artifact":
            continue
        require(type(msg["profile"]["test"]) is bool)
        if not msg["profile"]["test"]:
            continue
        manifest = str(Path(msg["manifest_path"]).relative_to(ROOT))
        require(tomllib.loads(files[manifest])["package"]["name"] == request["package"])
        target = msg["target"]
        source = str(Path(target["src_path"]).relative_to(ROOT))
        require(source in files and source.endswith(".rs") and msg["executable"] is None)
        require(isinstance(target["name"], str) and target["name"])
        require(isinstance(target["kind"], list) and target["kind"]
                and all(isinstance(k, str) and k for k in target["kind"]))
        key = (manifest, source, target["name"], *target["kind"])
        require(key not in targets and len(targets) < 64)
        targets.add(key)
    if code == 0:
        require(targets)
        return dict(stage="checked", targets=len(targets), signature=signature(sorted(targets)))
    if unreadable:
        require(not errors and len(unreadable) == 1)
        return dict(stage="registryUnavailable", line=unreadable.pop())
    require(errors)
    return dict(stage="diagnostics", errors=sorted(errors))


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
    if sys.argv[1:] in (["lean"], ["check"]):
        cargo.extend(["--config", "profile.test.opt-level=0",
                      "--config", 'profile.test.package."*".opt-level=0'])
    if sys.argv[1:] == ["check"]:
        return compile_tests([*cargo, "check", "--profile", "test", "--frozen", "--tests",
                              "--message-format=json", "--package", request["package"]], check=request)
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
        if sys.argv[1:] == ["check"]:
            require(request["standalone"] is None)
            return build(request)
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
