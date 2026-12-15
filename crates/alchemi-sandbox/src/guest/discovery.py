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
locate = full and request.get("failureLines") is True
skip_sites = full and request.get("skipSites") is True
if locate and skip_sites:
    sys.exit(125)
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
if locate:
    import subprocess
if locate or skip_sites:
    files = sorted(name for name in request["files"] if name != target and name.endswith(".py"))
    slots = {work / name: index for index, name in enumerate([target, *files])}
del request["files"]


def digest(ids):
    return hashlib.sha256(json.dumps(["pytest", sorted(ids)]).encode()).hexdigest()


def failure_site(item, call):
    # No names or strings from the traceback cross the guest boundary.
    slot = slots.get(item.path)
    test_line = failure_line = None
    if slot is not None:
        path, line, _ = item.location
        if work / path == item.path and type(line) is int and line >= 0:
            test_line = line + 1
    kind = "other"
    if call.excinfo is not None:
        error = call.excinfo.value
        trace = error.__traceback__
        while slot is not None and trace is not None:
            if trace.tb_frame.f_code.co_filename == str(item.path):
                failure_line = trace.tb_lineno
            trace = trace.tb_next
        for cls, label in ((AssertionError, "assertion"), (FileNotFoundError, "missingFile"),
                           (ImportError, "import"), (PermissionError, "permission"),
                           ((TimeoutError, subprocess.TimeoutExpired), "timeout"),
                           (subprocess.CalledProcessError, "process")):
            if isinstance(error, cls):
                kind = label
                break
    return slot, test_line, failure_line, kind


def skip_site(item, call):
    # A fixture can skip many tests. Prefer its deepest tracked frame.
    # A marker may leave only the collected test's definition available.
    trace = call.excinfo.value.__traceback__ if call.excinfo is not None else None
    site = None
    while trace is not None:
        slot = slots.get(Path(trace.tb_frame.f_code.co_filename))
        if slot is not None:
            site = ("frame", slot, trace.tb_lineno)
        trace = trace.tb_next
    if site:
        return site
    slot = slots.get(item.path)
    if slot is not None:
        path, line, _ = item.location
        if work / path == item.path and type(line) is int and line >= 0:
            return ("test", slot, line + 1)
    return ("unknown", None, None)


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
        if locate and report.failed:
            self.sites[(item.nodeid, report.when)] = failure_site(item, call)
        if skip_sites and report.skipped:
            self.sites[(item.nodeid, report.when)] = skip_site(item, call)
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
        self.sites = {}

    def skips(self, outcomes, added):
        # Bind every assignment, even those outside the bounded ranking.
        assignments = []
        counts = {}
        for name in self.names:
            if (added if name == expected_id else outcomes[name]) != "skipped":
                continue
            phases = [phase for phase, result, _ in self.records[name] if result == "skipped"]
            if len(phases) == 1:
                key = (phases[0], *self.sites[(name, phases[0])])
            else:
                key = ("multiple", "unknown", None, None)
            assignments.append((name, key))
            counts[key] = counts.get(key, 0) + 1
        ranked = sorted(counts, key=lambda key: (-counts[key], key))
        return dict(rows=[[*key, counts[key]] for key in ranked[:64]],
                    groups=len(counts), assignmentId=digest(assignments))

    def failures(self, retained, added):
        rows = []
        # Reserve zero for the new test so it cannot shift original positions.
        for index, name in enumerate([expected_id, *sorted(retained)]):
            if (added if index == 0 else retained[name]) != "failed":
                continue
            phases = [phase for phase, result, _ in self.records[name] if result == "failed"]
            if len(phases) == 1:
                phase = phases[0]
                slot, test, line, kind = self.sites[(name, phase)]
                rows.append([index, slot, test, line, phase, kind])
            else:
                rows.append([index, None, None, None, "multiple", "multiple"])
        return dict(rows=rows[:32], assignmentId=digest(rows))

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
        result = dict(suiteId=digest(self.names), retainedId=digest(outcomes),
                      outcomesId=digest(original), allOutcomesId=digest(self.records.items()), added=added,
                      retained={k: counts.count(k) for k in ("passed", "failed", "skipped", "xfailed", "xpassed")})
        if locate:
            result["failures"] = self.failures(outcomes, added)
        if skip_sites:
            result["skips"] = self.skips(outcomes, added)
        return result


stats = Suite() if full else Observation()
status = pytest.main(["-q", "-p", "no:cacheprovider"], plugins=[stats, *plugins])
if full:
    with os.fdopen(channel, "w") as stream:
        json.dump(stats.evidence(status), stream, separators=(",", ":"))
    sys.exit(0)
phases = [("setup", "passed"), ("call", "failed" if stats.line else "passed"), ("teardown", "passed")]
if (stats.invalid or not stats.names or stats.phases != (phases if stats.selected else [])
        or status != int(bool(stats.line))):
    sys.exit(125)
kept = [name for name in stats.names if name != expected_id]
with os.fdopen(channel, "w") as stream:
    json.dump(dict(collected=len(stats.names), suiteId=digest(stats.names), retainedId=digest(kept),
                   executed=int(stats.selected), assertionLine=stats.line), stream)
