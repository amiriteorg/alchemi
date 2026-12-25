"""Fixed test harness. Return counts, digests and optional fixed failure categories."""
import hashlib
import json
import os
from pathlib import Path
import signal
import sys
import unittest

# insert trusted imports.py


def version_data(text):
    # Match the host's literal version format. Treat even comments as untrusted data.
    import re
    if len(text) > 8192 or re.search(r"[^\n -~]", text):
        return False
    keys = set()
    for line in text.split("\n"):
        line = line.strip(" ")
        if not line or line.startswith("#"):
            continue
        entry = line.partition(" #")[0].rstrip(" ")
        match = re.fullmatch(
            r"([A-Z][A-Z0-9_]*_VERSION)=v?[0-9]{1,6}(?:\.[0-9]{1,6}){2}(?:rc[0-9]{1,6})?", entry
        )
        if not match or match[1] in keys:
            return False
        keys.add(match[1])
    return bool(keys)


def missing_slot(error):
    # Compare literal names only. Do not query the filesystem or interpret
    # parent traversals, subprocess search paths, or exception messages.
    name = error.filename
    if type(name) is not str or len(name) > 1024:
        return None
    if name.startswith("/work/"):
        name = name[len("/work/"):]
    else:
        try:
            if name.startswith("/") or os.getcwd() != "/work":
                return None
        except OSError:
            return None
        if name.startswith("./"):
            name = name[2:]
    return input_slots.get(hashlib.sha256(name.encode("utf-8", "surrogatepass")).hexdigest())


# Fixed categories only. Never copy exception names, messages or paths.
def record_failure(name, error, trace):
    if locate:
        # Keep only the deepest frame in this exact staged test. Ignore
        # conflicting locations for one parent (e.g. multiple subtests).
        line = None
        while trace is not None:
            if trace.tb_frame.f_code.co_filename == str(target):
                line = trace.tb_lineno
            trace = trace.tb_next
        if failure_lines.setdefault(name, line) != line:
            failure_lines[name] = None
    if not diagnose:
        return
    if isinstance(error, AssertionError):
        kind = "assertion"
    elif isinstance(error, FileNotFoundError):
        kind = "missingFile"
        if input_slots is not None:
            slot = missing_slot(error)
            # Attribute a failing parent at most once and only on agreement.
            if missing_slots.setdefault(name, slot) != slot:
                missing_slots[name] = None
    elif isinstance(error, ImportError):
        kind = "import"
    elif isinstance(error, PermissionError):
        kind = "permission"
    elif isinstance(error, (TimeoutError, subprocess.TimeoutExpired)):
        kind = "timeout"
    elif isinstance(error, subprocess.CalledProcessError):
        kind = "process"
    else:
        kind = "other"
    if failure_kinds.setdefault(name, kind) != kind:
        failure_kinds[name] = "multiple"


def unittest_results(paths, target):
    loader = unittest.TestLoader()
    tests = unittest.TestSuite()
    for path in paths:
        name = path.stem
        if not (name.startswith("test") or name.endswith("_test")):
            continue
        module = load_project(path)
        tests.addTests(loader.loadTestsFromModule(module))

    def ids(suite):
        for test in suite:
            if isinstance(test, unittest.TestSuite):
                yield from ids(test)
            else:
                if target and type(test).__module__ != module.__name__:
                    raise ValueError("foreign test")
                yield test.id()

    class Outcomes(unittest.TestResult):
        def __init__(self):
            super().__init__()
            self.passed = set()

        def addFailure(self, test, err):
            if diagnose:
                record_failure(test.id(), err[1], err[2])
            super().addFailure(test, err)

        def addError(self, test, err):
            if diagnose:
                record_failure(test.id(), err[1], err[2])
            super().addError(test, err)

        def addSubTest(self, test, subtest, err):
            if diagnose and err is not None:
                record_failure(test.id(), err[1], err[2])
            super().addSubTest(test, subtest, err)

        def addSuccess(self, test):
            self.passed.add(test.id())
            super().addSuccess(test)

    class TimedOutcomes(Outcomes):
        active = None

        def startTest(self, test):
            super().startTest(test)
            code = getattr(type(test), test._testMethodName).__code__
            if self.active is not None or Path(code.co_filename).resolve() != target:
                raise ValueError("ambiguous test method")
            self.active = (test, code.co_firstlineno, monotonic_ns())

        def stopTest(self, test):
            end = monotonic_ns()
            item, line, start = self.active
            name = test.id()
            if item is not test or name in durations:
                raise ValueError("ambiguous test duration")
            durations[name] = (line, (end - start) // 1_000_000)
            self.active = None
            super().stopTest(test)

    def test_id(item):
        # Multiple subtest failures count once against the collected parent.
        # A normal unittest may itself define a method named test_case.
        parent = getattr(item, "test_case", None)
        return (parent if isinstance(parent, unittest.TestCase) else item).id()

    names = list(ids(tests))
    if timing and len(names) > 1024:
        raise ValueError("too many timed tests")
    result = TimedOutcomes() if timing else Outcomes()
    tests.run(result)
    failed = {test_id(t) for t, _ in result.failures + result.errors}
    failed.update(test_id(t) for t in result.unexpectedSuccesses)
    skipped = {test_id(t) for t, _ in result.skipped + result.expectedFailures}
    if result.testsRun != len(names) or loader.errors or set(names) != result.passed | failed | skipped:
        raise ValueError("incomplete discovery")
    return names, failed, skipped - failed


def digest(ids):
    return hashlib.sha256(json.dumps([request["framework"], sorted(ids)]).encode()).hexdigest()


def pytest_results(pytest, target, async_plugin):
    class Outcomes:
        def __init__(self):
            self.names = []
            self.incomplete = False
            self.finished = set()
            self.failed = set()
            self.skipped = set()

        def pytest_collectreport(self, report):
            if report.skipped or report.failed:
                self.incomplete = True

        def pytest_deselected(self, items):
            if items:
                self.incomplete = True

        if scope:
            @pytest.hookimpl(wrapper=True, tryfirst=True)
            def pytest_collection_modifyitems(self, session, items):
                # Apply the operator range after the project's normal collection hooks.
                result = yield
                ids = [item.nodeid for item in items]
                if (self.incomplete or len(set(ids)) != len(ids) or digest(ids) != scope["fullSuiteId"]
                        or any(item.path.resolve() != target for item in items)):
                    raise ValueError("full collection mismatch")
                chosen = []
                for item in items:
                    filename, line, _ = item.location
                    if (type(line) is not int or line < 0
                            or (session.config.rootpath / filename).resolve() != target):
                        raise ValueError("unknown test location")
                    if scope["firstLine"] <= line + 1 <= scope["lastLine"]:
                        chosen.append(item)
                if not chosen:
                    raise ValueError("empty test range")
                self.expected = [item.nodeid for item in chosen]
                items[:] = chosen
                return result

        def pytest_collection_finish(self, session):
            config = session.config
            if async_plugin and (
                not config.pluginmanager.is_registered(async_plugin)
                or config.getoption("asyncio_mode") != "auto"
                or config.getini("asyncio_default_fixture_loop_scope") != "function"
            ):
                self.incomplete = True
            if target and any(item.path.resolve() != target for item in session.items):
                self.incomplete = True
            self.names = [item.nodeid for item in session.items]
            if scope and self.names != self.expected:
                self.incomplete = True

        def pytest_runtest_logreport(self, report):
            if report.failed:
                self.failed.add(report.nodeid)
            elif report.skipped or hasattr(report, "wasxfail"):
                self.skipped.add(report.nodeid)
            if report.when == "call":
                self.finished.add(report.nodeid)

    stats = Outcomes()
    args = ["-q", "-p", "no:cacheprovider", "--capture=no"]
    plugins = [stats]
    if diagnose:
        class Categories:
            @pytest.hookimpl(wrapper=True, tryfirst=True)
            def pytest_runtest_makereport(self, item, call):
                # The unittest adapter attaches exceptions during this hook.
                report = yield
                if report.failed and call.excinfo is not None:
                    record_failure(item.nodeid, call.excinfo.value, call.excinfo.value.__traceback__ if locate else None)
                return report

        plugins.append(Categories())
    if async_plugin:
        plugins.append(async_plugin)
        args.extend(["--asyncio-mode=auto", "-o", "asyncio_default_fixture_loop_scope=function"])
    if target:
        args.append(str(target))
    status = pytest.main(args, plugins=plugins)
    if status not in (0, 1, 5) or (status == 1) != bool(stats.failed):
        raise ValueError("collection or infrastructure failure")
    if stats.incomplete or set(stats.names) != stats.finished | stats.failed | stats.skipped:
        raise ValueError("incomplete test run")
    return stats.names, stats.failed, stats.skipped - stats.failed


def package_input(path, content):
    if len(content.encode()) > 65536 or len(str(path).encode()) > 512:
        return False

    def visible(parts):
        return all(not p.startswith(".") and p not in ("target", "node_modules", "dist", "coverage")
                   for p in parts)

    if path == Path("skills"):
        parts = content.split("/")
        return (len(parts) == 2 and parts[1] == "skills" and parts[0] != "skills"
                and visible(parts) and bool(parts[0]) and content.isascii()
                and all(c.isalnum() or c in "-_" for c in parts[0]))
    if path.name.endswith(".js"):
        return visible(path.parts) and any(
            p == "fixtures" or p.endswith("-fixtures") for p in path.parent.parts)
    for suffix in ((".claude-plugin", "plugin.json"), (".claude-plugin", "marketplace.json"),
                   (".codex-plugin", "plugin.json"), (".agents", "plugins", "marketplace.json")):
        if path.parts[-len(suffix):] == suffix:
            return visible(path.parts[:-len(suffix)]) and isinstance(json.loads(content), dict)
    return False


# Only the fixed Docker entry point can select the longer deadline.
memory_mode = sys.argv[1:] in (["memory-512"], ["memory-1024"], ["memory-2048"])
memory_limit = sys.argv[1][7:] if memory_mode else None
extended = memory_mode or sys.argv[1:] == ["image-comparison"]
helper_pair = sys.argv[1:] in (["python-helper-noexec"], ["python-helper-exec"])
executable = sys.argv[1:] == ["python-helper-exec"]
timing = sys.argv[1:] in (["python-timing"], ["python-timing-helpers"])
timing_helpers = sys.argv[1:] == ["python-timing-helpers"]
if extended or helper_pair or timing:
    del sys.argv[1:]
request = json.load(sys.stdin)
scope = request.get("pytestRange")
if scope is not None and (not extended or request["framework"] != "pytest"
                          or set(scope) != {"firstLine", "lastLine", "fullSuiteId"}
                          or type(scope["firstLine"]) is not int or type(scope["lastLine"]) is not int
                          or not 1 <= scope["firstLine"] <= scope["lastLine"]):
    sys.exit(125)
if extended and (not request.get("compareCases") or not request.get("diagnose")
                 or not request.get("target") or not request.get("pythonPaths")
                 or request.get("generatedHelpers") or request.get("original") or request.get("probe")):
    sys.exit(125)
package_files = request.get("packageFiles", {})
if package_files and (not request.get("target") or not request.get("pythonPaths")
                      or not request.get("diagnose") or request.get("original")
                      or len(package_files) > 32):
    sys.exit(125)
staged_package = {}
helpers = request.get("generatedHelpers", False)
if timing:
    if (helpers is not timing_helpers or request["framework"] != "unittest"
            or not request.get("target") or not request.get("pythonPaths")
            or not request.get("compareCases") or not request.get("diagnose")
            or request.get("original") or request.get("probe")):
        sys.exit(125)
    from time import monotonic_ns
    durations = {}
if helper_pair and (helpers is not executable or request.get("compareCases") is not True
                    or request.get("probe")):
    sys.exit(125)
if helpers or helper_pair:
    import tempfile
    if (type(helpers) is not bool or not request.get("target") or not request.get("pythonPaths")
            or not request.get("diagnose") or request.get("original")
            or (request.get("compareCases") and not (helper_pair or timing))
            or os.environ.get("TMPDIR") != "/fixtures" or tempfile.gettempdir() != "/fixtures"
            or not os.path.ismount("/fixtures")
            or bool(os.statvfs("/fixtures").f_flag & os.ST_NOEXEC) == helpers):
        sys.exit(125)
paths = []
fixtures = {}
shell_sources = request.get("shellSources", {})
if shell_sources and ("target" not in request or "pythonPaths" not in request):
    sys.exit(125)
# Link only to a matching regular tool in the read-only operator image.
# No source from the repository is made executable.
image_tools = request.get("imageTools", {})
if image_tools and ("target" not in request or "pythonPaths" not in request):
    sys.exit(125)
staged_tools = {}
staged_shell = {}
for filename, content in request["files"].items():
    path = Path(filename)
    if not path.resolve().is_relative_to("/work"):
        sys.exit(125)
    if filename in package_files:
        if (path.is_absolute() or str(path) != filename or not package_input(path, content)
                or filename in shell_sources or filename in image_tools):
            sys.exit(125)
        staged_package[filename] = fixtures[filename] = hashlib.sha256(content.encode()).hexdigest()
        if filename == "skills":
            # Never write through the link. Create it only after staging all files.
            continue
    elif filename in image_tools:
        checksum = hashlib.sha256(content.encode()).hexdigest()
        tool = Path("/opt/alchemi/tools", checksum)
        if (image_tools[filename] != checksum or tool.resolve() != tool
                or not tool.is_file() or tool.stat().st_uid != 0
                or tool.stat().st_mode & 0o7022 or not os.access(tool, os.X_OK)
                or tool.stat().st_size != len(content.encode())
                or tool.read_bytes() != content.encode()):
            sys.exit(125)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.symlink_to(tool)
        staged_tools[filename] = fixtures[filename] = checksum
        continue
    elif path.suffix == ".py":
        paths.append(path)
    elif filename in shell_sources and (path.suffix == ".sh" or (
        path.parent.name == "hooks" and path.name in ("pre-commit", "pre-push")
        and content.startswith(("#!/bin/sh\n", "#!/bin/bash\n", "#!/usr/bin/env bash\n"))
    )):
        staged_shell[filename] = fixtures[filename] = hashlib.sha256(content.encode()).hexdigest()
    elif "target" in request and (
        path.suffix in (".txt", ".json", ".csv", ".order")
        or ("pythonPaths" in request and (
            path.name == "VERSION" or (path.name == "versions.env" and version_data(content))
            or path.suffix in (".jsonl", ".svg", ".yaml", ".yml", ".md", ".toml", ".conf")
        ))
    ):
        fixtures[filename] = hashlib.sha256(content.encode()).hexdigest()
    else:
        sys.exit(125)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as output:
        output.write(content)

if staged_shell != shell_sources or staged_tools != image_tools or staged_package != package_files:
    sys.exit(125)
if "skills" in staged_package:
    directory = Path(request["files"]["skills"])
    if (directory.resolve() != Path("/work") / directory or not directory.is_dir()
            or not any(Path(p).parent.parent == directory and Path(p).name == "SKILL.md"
                       for p in fixtures)):
        sys.exit(125)
    Path("skills").symlink_to(directory, target_is_directory=True)

channel = os.dup(1)
with open(os.devnull, "w") as sink:
    for fd in (1, 2):
        os.dup2(sink.fileno(), fd)
signal.alarm(120 if extended or timing else 60 if helpers or helper_pair else 30 if staged_tools else 6)
os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
if request["framework"] == "pytest":
    import pytest
diagnose = request.get("diagnose", False)
failure_kinds = {}
locate = request.get("failureLines", False)
failure_lines = {}
if locate and not diagnose:
    sys.exit(125)
missing_slots = {}
input_slots = None
if "inputHashes" in request:
    if not diagnose or "target" not in request or "inputCommit" not in request:
        sys.exit(125)
    input_slots = {h: i for i, h in enumerate(request["inputHashes"])}
if diagnose:
    if "target" not in request:
        sys.exit(125)
    import subprocess
async_plugin = None
if request.get("pytestAsyncio"):
    if request["framework"] != "pytest" or "target" not in request:
        sys.exit(125)
    # Import from the isolated image before either project root is visible.
    import pytest_asyncio.plugin as async_plugin
sys.path.insert(0, "/work")
target = None
if "target" in request:
    selected = Path(request["target"])
    if selected not in paths or not request.get("replay") or "added" in request:
        sys.exit(125)
    target = selected.resolve()
    root = request.get("pythonRoot", "")
    if root:
        directory = Path("/work", root).resolve()
        if not directory.is_relative_to("/work") or not directory.is_dir():
            sys.exit(125)
        sys.path.insert(0, str(directory))
    material = [request["framework"], root, str(selected)]
    for path, checksum in sorted(fixtures.items()):
        material.extend([path, checksum])
    if "pythonPaths" in request:
        material.extend(["input-manifest/v1", *request["pythonPaths"], ""])
        material.extend(sorted(str(path) for path in paths))
    if staged_package:
        material.extend(["package-files/v1", *sorted(staged_package)])
    if staged_shell:
        material.append("shell-sources/v1")
    if staged_tools:
        material.extend(["image-tools/v1", *sorted(staged_tools)])
    if helpers:
        material.append("generated-helpers/v1")
    if request.get("original"):
        original_paths = sorted(str(path) for path in paths)
    paths = [selected]
    if async_plugin:
        material.append("pytest-asyncio/auto/function/v1")
    if diagnose:
        material.append("failure-kinds/v1")
    if input_slots is not None:
        table = hashlib.sha256("\0".join(request["inputHashes"]).encode()).hexdigest()
        material.extend(["missing-inputs/v1", request["inputCommit"], table])
    if locate:
        material.append("failure-lines/v1")
    if request.get("probe"):
        if not diagnose or "pythonPaths" not in request or request.get("original"):
            sys.exit(125)
        material.append("fixture-probe/v1")
    if request.get("original"):
        if not diagnose:
            sys.exit(125)
        entries = [item for path in original_paths for item in
                   (path, hashlib.sha256(request["files"][path].encode()).hexdigest())]
        material.extend(["original-python/v1", hashlib.sha256("\0".join(entries).encode()).hexdigest()])
    if timing:
        material.append("unittest-timing/120/v1")
    elif memory_mode:
        material.append(f"memory-comparison/{memory_limit}/120/v1")
    elif helper_pair:
        material.append("helper-comparison/60/v1")
    elif extended:
        material.append("image-comparison/120/v1")
    if scope:
        material.append(f"pytest-range/v1/{scope['fullSuiteId']}/{scope['firstLine']}-{scope['lastLine']}")
    if request.get("compareCases"):
        if not diagnose or request.get("probe"):
            sys.exit(125)
        material.append("replay-cases/v1")
    selection = hashlib.sha256("\0".join(material).encode()).hexdigest()
if request["framework"] == "unittest":
    names, failed, skipped = unittest_results(paths, target)
elif request["framework"] == "pytest":
    names, failed, skipped = pytest_results(pytest, target, async_plugin)
else:
    sys.exit(125)
if len(set(names)) != len(names):
    sys.exit(125)


reply = dict(id=digest(names), collected=len(names), failed=len(failed), skipped=len(skipped))
if timing:
    if set(names) != durations.keys():
        sys.exit(125)
    # Private positions in suite ID order. Only grouped lines leave the CLI.
    reply["durations"] = [durations[name] for name in sorted(names)]
if target:
    reply["selection"] = selection
if diagnose:
    groups = {}
    mapping = []
    matches = {}
    sites = {}
    for name in sorted(failed):
        kind = failure_kinds.get(name, "other")
        groups[kind] = groups.get(kind, 0) + 1
        slot = missing_slots.get(name) if kind == "missingFile" else None
        if slot is not None:
            matches[slot] = matches.get(slot, 0) + 1
        mapping.append([name, kind, slot] if input_slots is not None else [name, kind])
        if locate:
            line = failure_lines.get(name)
            mapping[-1].append(line)
            if line is not None:
                sites[line, kind] = sites.get((line, kind), 0) + 1
    reply["profile"] = dict(id=digest(mapping), counts=groups)
    if locate:
        reply["profile"]["lines"] = [
            dict(line=line, kind=kind, count=sites[line, kind])
            for line, kind in sorted(sites)[:16]
        ]
    if request.get("probe") or request.get("compareCases"):
        # Positions refer only to this sorted suite. Never return names.
        if len(failed) + len(skipped) > 4096:
            sys.exit(125)
        ordered = sorted(names)
        reply["profile"]["cases"] = {
            "failed": [i for i, name in enumerate(ordered) if name in failed],
            "skipped": [i for i, name in enumerate(ordered) if name in skipped],
        }
    if input_slots is not None:
        reply["profile"]["matches"] = sorted(matches.items())
if request.get("replay") and failed:
    reply["failureId"] = digest(failed)
if "added" in request:
    # Remove only the exact generated test IDs. A same-size replacement must change the digest.
    added = set(request["added"])
    if not added.issubset(names) or len(added) != len(request["added"]):
        sys.exit(125)
    reply["retained"] = digest(set(names) - added)
with os.fdopen(channel, "w") as stream:
    json.dump(reply, stream)
