"""Regression controls for the installed engineering kit. No external tools required."""
from contextlib import redirect_stdout
import importlib.util
import io
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


path = Path(__file__).resolve().parents[1] / ".agents/lib/eng.py"
spec = importlib.util.spec_from_file_location("alchemi_eng", path)
eng = importlib.util.module_from_spec(spec)
spec.loader.exec_module(eng)

CLEAN = {
    "semgrep": {"results": [], "errors": [], "paths": {"scanned": ["app.js"]}},
    "gitleaks": [],
    "osv-scanner": {"results": []},
    "zizmor": [],
}
HITS = {
    "semgrep": {**CLEAN["semgrep"], "results": [{"check_id": "test", "path": "app.js"}]},
    "gitleaks": [{"RuleID": "test", "File": "app.js"}],
    "osv-scanner": {"results": [{"source": {"path": "Cargo.lock"}, "packages": [
        {"package": {"name": "sample"}, "vulnerabilities": [{"id": "test"}]}]}]},
    "zizmor": [{"ident": "test"}],
}


class ScannerEvidence(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        (self.root / "policy.yml").write_text("rules: []")
        self.config = {"security": {"semgrep_config": "policy.yml", "gitleaks_history": True}}
        for target, attr, value in [(eng, "tool_version", "fixture"), (eng.shutil, "which", "/fixture")]:
            mock = patch.object(target, attr, return_value=value)
            mock.start()
            self.addCleanup(mock.stop)

    def simulate(self, name, payload, code=0, timed_out=False, stale=False):
        out = Path(tempfile.mkdtemp(dir=self.root))
        if stale:
            (out / (name + ".json")).write_text(json.dumps(CLEAN[name]))

        def run(args, **kw):
            text = ""
            if payload is not None:
                raw = payload if isinstance(payload, bytes) else json.dumps(payload).encode()
                if name == "zizmor":
                    text = raw.decode()
                else:
                    flag = {"gitleaks": "--report-path", "semgrep": "--output",
                            "osv-scanner": "--output-file"}[name]
                    Path(args[args.index(flag) + 1]).write_bytes(raw)
            return eng.Res(code, text, "", 0.1, timed_out)

        with patch.object(eng, "sh", run):
            result = eng.run_scanner(self.root, self.config, name, out)
        self.assertNotIn("PRIVATE", json.dumps(result))
        return result

    def test_only_clean_matching_results_pass(self):
        for name, clean in CLEAN.items():
            code = 12 if name == "zizmor" else 1
            for report, rc, status, count in [
                (clean, 0, "pass", 0), (HITS[name], code, "findings", 1),
                (clean, code, "error", 0), (HITS[name], 0, "error", 1),
                (clean, 2, "error", 0),
            ]:
                with self.subTest(tool=name, rc=rc, status=status):
                    r = self.simulate(name, report, rc)
                    self.assertEqual((r["status"], r["findings"]), (status, count))
            expired = self.simulate(name, clean, timed_out=True)
            self.assertEqual((expired["status"], expired["reason"]), ("error", "timeout"))

    def test_absent_invalid_and_ambiguous_evidence(self):
        for name in CLEAN:
            for body in [None, b"", b'{"PRIVATE":', {}, 1, [None], b'[NaN]',
                         b'{"results":[{}],"results":[],"errors":[],"paths":{"scanned":["x"]}}']:
                with self.subTest(tool=name, report=body):
                    self.assertEqual(self.simulate(name, body)["status"], "error")
            if name != "zizmor":
                self.assertEqual(self.simulate(name, None, stale=True)["status"], "error")
                self.assertEqual(self.simulate(name, b"\xff")["status"], "error")

    def test_partial_semgrep_does_not_hide_hits(self):
        for fields in [{"errors": [{"message": "PRIVATE"}]}, {"skipped_rules": [{}]},
                       {"paths": {"scanned": []}}, {"paths": {"scanned": "x"}},
                       {"skipped_rules": None}, {"paths": {"scanned": ["other"]}}]:
            r = self.simulate("semgrep", {**HITS["semgrep"], **fields}, 1)
            self.assertEqual((r["status"], r["findings"]), ("error", 1))
        for key in ["errors", "results", "paths"]:
            missing = dict(CLEAN["semgrep"])
            del missing[key]
            self.assertEqual(self.simulate("semgrep", missing)["status"], "error")

    def test_osv_nested_errors(self):
        for report in [{"results": [], "error": "PRIVATE"}, {"results": [{}]},
                       {"results": [{"packages": [], "errors": ["PRIVATE"]}]},
                       {"results": [{"source": {"path": "Cargo.lock"},
                                     "packages": [{"package": {"name": "sample"}, "error": "PRIVATE"}]}]}]:
            self.assertEqual(self.simulate("osv-scanner", report)["status"], "error")

    def test_gate_records_a_blocked_missing_report_and_rejects_mixed_evidence(self):
        mixed = {**HITS["semgrep"], "errors": [{}]}
        for report, require, expected in [(None, True, 2), (mixed, False, 1)]:
            root = Path(tempfile.mkdtemp(dir=self.root))
            config = root / ".agents"
            config.mkdir()
            (config / "policy.yml").touch()
            settings = {"commands": {"full": ["true"]}, "security": {
                "required": ["semgrep"] if require else [],
                "optional": [] if require else ["semgrep"], "semgrep_config": ".agents/policy.yml"}}
            (config / "engineering.json").write_text(json.dumps(settings))

            def run(args, **kw):
                if args[0] == "/fixture":
                    if report:
                        Path(args[args.index("--output") + 1]).write_text(json.dumps(report))
                    return eng.Res(0, "", "", 0)
                return eng.Res(0 if args == "true" else 1, "", "", 0)

            args = SimpleNamespace(root=root, profile="full", skip_security=False, changed=False,
                                   out=root / "reports", json=True, require=True)
            with patch.object(eng, "sh", run), redirect_stdout(io.StringIO()):
                self.assertEqual(eng.cmd_security(args), expected)
                self.assertEqual(eng.cmd_verify(args), expected)
            records = list((config / "evidence").glob("*.json"))
            self.assertEqual(len(records), 1)
            evidence = json.loads(records[0].read_text())
            self.assertEqual(evidence["verdict"]["status"], "blocked" if require else "fail")
            self.assertEqual(evidence["security"][0]["status"], "error")
            self.assertEqual(evidence["security"][0]["findings"], None if require else 1)

    def test_osv_no_sources_and_timeouts_are_distinct(self):
        for timed_out in [False, True]:
            res = eng.Res(128, "", "No package sources found", 0.1, timed_out)
            with patch.object(eng, "sh", return_value=res) as run, patch.object(eng, "lockfiles", return_value=[]):
                result = eng.run_scanner(self.root, self.config, "osv-scanner", self.root)
                self.assertEqual(result["status"], "error" if timed_out else "skipped")
                self.assertEqual(run.call_count, 1)

    def test_no_source_retry_requires_its_own_output(self):
        (self.root / "Cargo.lock").touch()
        initial = eng.Res(128, "", "No package sources found", 0.1)

        def run(args, **kw):
            if "--recursive" in args:
                return initial
            self.assertEqual(Path(args[args.index("--output-file") + 1]).name, "osv-scanner-retry.json")
            return eng.Res(0, "", "", 0.2)

        with patch.object(eng, "sh", run), patch.object(eng, "lockfiles", return_value=["Cargo.lock"]):
            result = eng.run_scanner(self.root, self.config, "osv-scanner", self.root)
            self.assertEqual((result["status"], result["duration_s"]), ("error", 0.3))

    def test_no_source_message_cannot_erase_osv_findings(self):
        def run(args, **kw):
            output = Path(args[args.index("--output-file") + 1])
            if "--recursive" in args:
                output.write_text(json.dumps(HITS["osv-scanner"]))
                return eng.Res(128, "", "No package sources found", 0.1)
            output.write_text(json.dumps(CLEAN["osv-scanner"]))
            return eng.Res(0, "", "", 0.2)

        with patch.object(eng, "sh", run), patch.object(eng, "lockfiles", return_value=["Cargo.lock"]):
            result = eng.run_scanner(self.root, self.config, "osv-scanner", self.root)
            self.assertEqual((result["status"], result["findings"]), ("error", 1))


if __name__ == "__main__":
    unittest.main()
