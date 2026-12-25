"""Contract checks for the Git review benchmark, using the local release CLI."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import benchmark_review


class ReviewBenchmark(unittest.TestCase):
    def test_requires_a_changed_test_and_a_blocking_diagnostic(self):
        binary = Path(__file__).resolve().parents[1] / "target/release/alchemi"
        env = {"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": "/dev/null",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "Tests",
               "GIT_AUTHOR_EMAIL": "test@example.invalid", "GIT_COMMITTER_NAME": "Tests",
               "GIT_COMMITTER_EMAIL": "test@example.invalid"}
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            benchmark_review.fixture(root, 2, env, large=True)
            self.assertGreater((root / "src/large.ts").stat().st_size, 256 * 1024)
            data, measurement = benchmark_review.measure(binary, root, env)
            report = json.loads(data)
            self.assertEqual(report["impact"]["changed"], ["src/0/item1.test.ts"])
            self.assertEqual(report["existing"], 3)
            self.assertEqual([f["rule"] for f in report["findings"]],
                             ["alchemi.quality.focused-test"])
            self.assertGreater(measurement["ms"], 0)

            # A fast but empty comparison is not a valid benchmark sample.
            subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "commit",
                            "--allow-empty", "-qm", "unchanged"], cwd=root, env=env, check=True)
            with self.assertRaisesRegex(RuntimeError, "Unexpected review outcome"):
                benchmark_review.measure(binary, root, env)


if __name__ == "__main__":
    unittest.main()
