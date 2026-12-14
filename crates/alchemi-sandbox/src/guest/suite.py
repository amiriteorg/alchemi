"""Fixed test harness. Only counts and a digest leave the isolated container."""
import hashlib
import importlib
import json
import os
from pathlib import Path
import signal
import sys
import unittest


def unittest_results(paths):
    loader = unittest.TestLoader()
    tests = unittest.TestSuite()
    for path in paths:
        name = path.stem
        if not (name.startswith("test") or name.endswith("_test")):
            continue
        module = importlib.import_module(".".join(path.with_suffix("").parts))
        if Path(module.__file__).resolve() != path.resolve():
            raise ValueError("unexpected test module")
        tests.addTests(loader.loadTestsFromModule(module))

    def ids(suite):
        for test in suite:
            if isinstance(test, unittest.TestSuite):
                yield from ids(test)
            else:
                yield test.id()

    class Outcomes(unittest.TestResult):
        def __init__(self):
            super().__init__()
            self.passed = set()

        def addSuccess(self, test):
            self.passed.add(test.id())
            super().addSuccess(test)

    def test_id(item):
        # Multiple subtest failures count once against the collected parent.
        return getattr(item, "test_case", item).id()

    names = list(ids(tests))
    result = Outcomes()
    tests.run(result)
    failed = {test_id(t) for t, _ in result.failures + result.errors}
    failed.update(test_id(t) for t in result.unexpectedSuccesses)
    skipped = {test_id(t) for t, _ in result.skipped + result.expectedFailures}
    if result.testsRun != len(names) or loader.errors or set(names) != result.passed | failed | skipped:
        raise ValueError("incomplete discovery")
    return names, failed, len(skipped - failed)


def pytest_results(pytest):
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

        def pytest_collection_finish(self, session):
            self.names = [item.nodeid for item in session.items]

        def pytest_runtest_logreport(self, report):
            if report.failed:
                self.failed.add(report.nodeid)
            elif report.skipped or hasattr(report, "wasxfail"):
                self.skipped.add(report.nodeid)
            if report.when == "call":
                self.finished.add(report.nodeid)

    stats = Outcomes()
    status = pytest.main(["-q", "-p", "no:cacheprovider", "--capture=no"], plugins=[stats])
    if status not in (0, 1, 5) or (status == 1) != bool(stats.failed):
        raise ValueError("collection or infrastructure failure")
    if stats.incomplete or set(stats.names) != stats.finished | stats.failed | stats.skipped:
        raise ValueError("incomplete test run")
    return stats.names, stats.failed, len(stats.skipped - stats.failed)


request = json.load(sys.stdin)
paths = []
for filename, content in request["files"].items():
    path = Path(filename)
    if path.suffix != ".py" or not path.resolve().is_relative_to("/work"):
        sys.exit(125)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as output:
        output.write(content)
    paths.append(path)

channel = os.dup(1)
with open(os.devnull, "w") as sink:
    for fd in (1, 2):
        os.dup2(sink.fileno(), fd)
signal.alarm(6)
os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
if request["framework"] == "pytest":
    import pytest
sys.path.insert(0, "/work")
if request["framework"] == "unittest":
    names, failed, skipped = unittest_results(paths)
elif request["framework"] == "pytest":
    names, failed, skipped = pytest_results(pytest)
else:
    sys.exit(125)
if len(set(names)) != len(names):
    sys.exit(125)



def digest(ids):
    return hashlib.sha256(json.dumps([request["framework"], sorted(ids)]).encode()).hexdigest()


reply = dict(id=digest(names), collected=len(names), failed=len(failed), skipped=skipped)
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
