"""Collect without path arguments, run only the generated item, export no names."""
import hashlib
import json
import os
from pathlib import Path
import signal
import sys

channel = os.dup(1)
with open(os.devnull, "w") as sink:
    for fd in (1, 2):
        os.dup2(sink.fileno(), fd)
signal.alarm(30)
os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
import pytest

request = json.load(sys.stdin)
plugins = []
if request["asyncio"]:
    import pytest_asyncio.plugin as plugin
    plugins.append(plugin)
work = Path("/work")
if Path.cwd() != work:
    sys.exit(125)
for name, data in request["files"].items():
    path = Path(name)
    if path.is_absolute() or str(path) != name or ".." in path.parts or ".git" in path.parts:
        sys.exit(125)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as output:
        output.write(bytes.fromhex(data))
for name in request["executable"]:
    if name not in request["files"]:
        sys.exit(125)
    Path(name).chmod(0o700)
sys.path.insert(0, str(work))
if request["pythonRoot"]:
    root = (work / request["pythonRoot"]).resolve()
    if not root.is_relative_to(work) or not root.is_dir():
        sys.exit(125)
    sys.path.insert(0, str(root))
target = request["testFile"]
expected_id = target + "::Regression::test_observed_output"
present = target in request["files"]
del request["files"]


def digest(ids):
    return hashlib.sha256(json.dumps(["pytest", sorted(ids)]).encode()).hexdigest()


class Observation:
    def __init__(self):
        self.names = []
        self.phases = []
        self.selected = False
        self.invalid = False
        self.line = 0

    def pytest_collectreport(self, report):
        if report.skipped or report.failed:
            self.invalid = True

    def pytest_deselected(self, items):
        if items:
            self.invalid = True

    @pytest.hookimpl(wrapper=True, tryfirst=True)
    def pytest_runtestloop(self, session):
        # Wait until project hooks have applied their discovery rules.
        self.names = [item.nodeid for item in session.items]
        chosen = [item for item in session.items if item.path.resolve() == work / target]
        self.selected = bool(chosen)
        if (not self.names or len(set(self.names)) != len(self.names)
                or (chosen and (not present or [item.nodeid for item in chosen] != [expected_id]))
                or (expected_id in self.names) != self.selected):
            self.invalid = True
        session.items[:] = [] if self.invalid else chosen
        return (yield)

    @pytest.hookimpl(wrapper=True, tryfirst=True)
    def pytest_runtest_makereport(self, item, call):
        report = yield
        if report.failed and call.excinfo is not None and isinstance(call.excinfo.value, AssertionError):
            trace = call.excinfo.value.__traceback__
            while trace is not None:
                if trace.tb_frame.f_code.co_filename == str(work / target):
                    self.line = trace.tb_lineno
                trace = trace.tb_next
        return report

    def pytest_runtest_logreport(self, report):
        if report.nodeid != expected_id or hasattr(report, "wasxfail"):
            self.invalid = True
        self.phases.append((report.when, report.outcome))


stats = Observation()
status = pytest.main(["-q", "-p", "no:cacheprovider"], plugins=[stats, *plugins])
phases = [("setup", "passed"), ("call", "failed" if stats.line else "passed"), ("teardown", "passed")]
if (stats.invalid or not stats.names or stats.phases != (phases if stats.selected else [])
        or status != int(bool(stats.line))):
    sys.exit(125)
kept = [name for name in stats.names if name != expected_id]
with os.fdopen(channel, "w") as stream:
    json.dump(dict(collected=len(stats.names), suiteId=digest(stats.names), retainedId=digest(kept),
                   executed=int(stats.selected), assertionLine=stats.line), stream)
