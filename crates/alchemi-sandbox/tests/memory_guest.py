"""Simulate local cgroup v2 samples without consuming excess memory."""
from pathlib import Path
import runpy
import unittest
from unittest.mock import patch

guest = runpy.run_path(str(Path(__file__).parents[1] / "src/guest/memory.py"))


class MemoryTests(unittest.TestCase):
    def sample(self, events=b"oom 1\noom_kill 2\n", cap=b"536870912", swap=b"0", group=b"0::/\n"):
        with patch.object(Path, "read_bytes", side_effect=[group, cap, swap, events]):
            return guest["sample"](512)

    def test_require_the_exact_local_limit(self):
        self.assertEqual(self.sample(), (1, 2))
        for cap in [b"max", b"1073741824", b"0"]:
            self.assertIsNone(self.sample(cap=cap))
        self.assertIsNone(self.sample(group=b"0::/shared\n"))
        self.assertIsNone(self.sample(swap=b"1"))
        with patch.object(Path, "read_bytes", side_effect=PermissionError):
            self.assertIsNone(guest["sample"](512))

    def test_counter_integrity(self):
        for events in [b"oom 1", b"oom_kill 2", b"oom 3\noom_kill -1",
                       b"oom 1\noom 1\noom_kill 2", b"oom 1\noom_kill 2\nextra a b"]:
            self.assertIsNone(self.sample(events=events))
        self.assertEqual(self.sample(events=b"high 1\noom_kill 0\noom 0"), (0, 0))

    def test_only_both_increases_show_a_kill(self):
        observe = guest["observation"]
        for after in [None, (0, 0), (0, 5), (5, 0)]:
            self.assertEqual(observe((1, 2), after), "unavailable")
        self.assertEqual(observe((1, 2), (1, 2)), "quiet")
        self.assertEqual(observe((1, 2), (2, 2)), "partial")
        self.assertEqual(observe((1, 2), (1, 3)), "partial")
        self.assertEqual(observe((1, 2), (2, 4)), "oomKill")

    def test_no_launch_without_a_confirmed_limit(self):
        with patch("subprocess.Popen") as launch, patch.object(Path, "read_bytes", return_value=b"max"):
            for limit in ["512", "1024", "2048", "4096"]:
                with self.assertRaises(SystemExit) as result:
                    guest["main"](limit, "")
                self.assertEqual(result.exception.code, 125)
            launch.assert_not_called()


if __name__ == "__main__":
    unittest.main()
