"""Default pytest discovery or an explicitly authorized suite. Export no names."""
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
# Only the host's fixed Docker entry point selects full execution.
full = sys.argv[1:] == ["suite"]
del sys.argv[1:]
signal.alarm(120 if full else 30)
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
        if self.invalid or not full:
            session.items[:] = [] if self.invalid else chosen
        return (yield)

    @pytest.hookimpl(wrapper=True, tryfirst=True)
    def pytest_runtest_makereport(self, item, call):
        report = yield
        if not full and report.failed and call.excinfo is not None and isinstance(call.excinfo.value, AssertionError):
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


class Suite(Observation):
    def __init__(self):
        super().__init__()
        self.records = {}

    def pytest_runtest_logreport(self, report):
        self.records.setdefault(report.nodeid, []).append(
            (report.when, report.outcome, hasattr(report, "wasxfail")))

    def evidence(self, status):
        if (self.invalid or not self.names or self.selected != present
                or set(self.names) != self.records.keys()):
            sys.exit(125)
        outcomes = {}
        for name, records in self.records.items():
            # A skipped or failed setup prevents the call. Always require teardown.
            expected = ["setup", "teardown"]
            if records[0][1] == "passed":
                expected.insert(1, "call")
            if ([phase for phase, _, _ in records] != expected
                    or any(result not in ("passed", "failed", "skipped") for _, result, _ in records)):
                sys.exit(125)
            if any(result == "failed" for _, result, _ in records):
                outcomes[name] = "failed"
            elif any(xfail for _, _, xfail in records):
                outcomes[name] = "xfailed" if any(r == "skipped" for _, r, _ in records) else "xpassed"
            elif any(result == "skipped" for _, result, _ in records):
                outcomes[name] = "skipped"
            else:
                outcomes[name] = "passed"
        if status != int("failed" in outcomes.values()):
            sys.exit(125)
        added = outcomes.pop(expected_id, "absent")
        # Bind every original identity to its phase results, even when counts tie.
        original = [(name, self.records[name]) for name in outcomes]
        counts = list(outcomes.values())
        return dict(suiteId=digest(self.names), retainedId=digest(outcomes),
                    outcomesId=digest(original), allOutcomesId=digest(self.records.items()), added=added,
                    retained={k: counts.count(k) for k in ("passed", "failed", "skipped", "xfailed", "xpassed")})


stats = Suite() if full else Observation()
status = pytest.main(["-q", "-p", "no:cacheprovider"], plugins=[stats, *plugins])
if full:
    with os.fdopen(channel, "w") as stream:
        json.dump(stats.evidence(status), stream)
    sys.exit(0)
phases = [("setup", "passed"), ("call", "failed" if stats.line else "passed"), ("teardown", "passed")]
if (stats.invalid or not stats.names or stats.phases != (phases if stats.selected else [])
        or status != int(bool(stats.line))):
    sys.exit(125)
kept = [name for name in stats.names if name != expected_id]
with os.fdopen(channel, "w") as stream:
    json.dump(dict(collected=len(stats.names), suiteId=digest(stats.names), retainedId=digest(kept),
                   executed=int(stats.selected), assertionLine=stats.line), stream)
