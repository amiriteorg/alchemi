"""Contract checks for the gate benchmark, using the local release CLI."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import benchmark_gate

BINARY = Path(__file__).resolve().parents[1] / "target/release/alchemi"
PARTS = 2


class GateBenchmark(unittest.TestCase):
    def setUp(self):
        self.env = {"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": "/dev/null",
                    "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "Tests",
                    "GIT_AUTHOR_EMAIL": "test@example.invalid", "GIT_COMMITTER_NAME": "Tests",
                    "GIT_COMMITTER_EMAIL": "test@example.invalid"}
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = temp.name
        benchmark_gate.fixture(Path(temp.name), PARTS + 1, PARTS, self.env)

    def round_of(self, mode, memory=64):
        return benchmark_gate.round_of(mode, BINARY, self.root, self.env, PARTS, memory)

    def test_every_mode_decides_the_same_about_real_findings(self):
        decisions, alone = self.round_of("alone")
        self.assertEqual(sorted(alone), ["partsMs", "wholeMs"])
        parts = [json.loads(decision) for decision in decisions]
        found = [[(task["rule"], task["owner"]) for task in part["tasks"]] for part in parts]
        # Each part swallows an error and adds a file that no test imports.
        self.assertEqual(found[:PARTS], [[("quality.empty-catch", owner), ("testing.no-import", owner)]
                                         for owner in ["0", "1"]])
        # The whole has the findings of both parts and names who brought them.
        self.assertEqual(sorted(found[PARTS]), sorted(sum(found[:PARTS], [])))
        for mode in ["oneByOne", "atOnce"]:
            shared, row = self.round_of(mode)
            self.assertEqual(shared, decisions, mode)
            self.assertGreater(row["ms"], 0)
            self.assertGreater(row["processMiB"], row["indexMiB"])
            self.assertGreater(row["indexMiB"], 0)

    def test_a_run_that_measures_something_else_is_refused(self):
        def refused(question, socket=None):
            with self.assertRaisesRegex(RuntimeError, "Unexpected gate outcome"):
                benchmark_gate.decide(BINARY, self.root, self.env, question, socket)

        # No finding, a wrong revision and a decision made without the server.
        refused(["--head", "base"])
        refused(["--head", "missing"])
        refused(["--head", "part-0"], os.path.join(self.root, "nobody"))


if __name__ == "__main__":
    unittest.main()
