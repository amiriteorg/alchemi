"""Simulate guest counters without compiling code or consuming guest memory."""
import io
import json
from pathlib import Path
from types import SimpleNamespace
import runpy
import unittest
from unittest.mock import patch

guest = runpy.run_path(str(Path(__file__).parents[1] / "src/guest/rust.py"))
plain = {"stage": "buildUnavailable"}


def sample(events=b"oom 1\noom_kill 2\n", limit=b"2147483648", group=b"0::/\n"):
    return [group, limit, events]


class RustBuildTests(unittest.TestCase):
    def test_check_samples_only_large_compilers_and_resolves_unique_dependencies(self):
        dep = dict(name="big-lib", version="1", source="git+private")
        lock = [dict(name="app"), dep]
        pkg = guest["compiler_package"]
        self.assertEqual(pkg(lock, {b"big_lib"}), 1)
        for text, labels in [(lock, set()), (lock, {b"app"}), (lock, {b"missing"}),
                             (lock, {b"big_lib", b"other"}),
                             (lock + [dict(name="big_lib")], {b"big_lib"})]:
            self.assertIsNone(pkg(text, labels))
        sample = guest["compiler_label"]
        with patch("os.sysconf", return_value=4096):
            args = b"/private/rustc\0--crate-name\0big_lib\0/private/a.rs\0"
            for pages, command, expected in [(786431, args, None), (786432, args, b"big_lib"),
                                              (786432, b"other\0--crate-name\0big_lib\0", None),
                                              (786432, b"rustc\0--crate-name\0no-terminator", None)]:
                self.assertEqual(sample(str(pages).encode(), command), expected)

    def test_sampler_ignores_disappearing_processes_and_keeps_only_the_label(self):
        data = io.BytesIO(b"/private/bin/rustc\0--crate-name\0example\0private.rs\0")
        with patch.object(Path, "glob", return_value=[Path("/proc/1"), Path("/proc/2")]), \
                patch.object(Path, "read_bytes", side_effect=[b"6400000000", FileNotFoundError(), b"rustc\n", b"999999 786432"]), \
                patch.object(Path, "open", return_value=data), patch("os.sysconf", return_value=4096):
            labels = guest["large_compilers"]()
        self.assertEqual(labels, {b"example"})

    def test_sampler_does_not_count_an_earlier_large_dependency_with_headroom(self):
        with patch.object(Path, "read_bytes", side_effect=[b"5600000000", b"bad", PermissionError()]), \
                patch.object(Path, "glob", return_value=[]) as pids:
            for _ in range(3):
                self.assertEqual(guest["large_compilers"](), set())
        pids.assert_not_called()

    def test_pressure_samples_expire_and_stop_at_the_first_memory_kill(self):
        stop = unittest.mock.Mock()
        stop.wait.return_value = False
        before = (6144, 0, 0)
        samples = [before] * 6 + [(6144, 1, 1)]
        labels = set()
        with patch.dict(guest["sample_compilers"].__globals__,
                        memory_sample=unittest.mock.Mock(side_effect=samples),
                        large_compilers=unittest.mock.Mock(side_effect=[{b"earlier"}, set(), set(),
                                                                      set(), set(), {b"recent"}])):
            guest["sample_compilers"](stop, labels, before)
        self.assertEqual(labels, {b"recent"})

    def test_only_a_memory_kill_can_export_the_locked_index(self):
        def observe(events, lock, labels):
            def check_capture(args, collected, before):
                collected.update(labels)
                return 101, ["PRIVATE"]
            parser = SimpleNamespace(loads=lambda text: lock)
            limit = b"6442450944"
            readings = sample(limit=limit) + sample(events, limit)
            with patch.dict("sys.modules", tomllib=parser), patch.object(Path, "read_bytes", side_effect=readings), \
                    patch.dict(guest["main"].__globals__, check_capture=check_capture,
                               checked_targets=lambda *_: {"stage": "ordinary"}):
                try:
                    return guest["compile_tests"]([], {"files": {"Cargo.lock": "PRIVATE"}})
                except guest["BuildFailed"] as error:
                    return dict(plain, **error.args[0])
        lock = {"package": [dict(name="example", source="registry+private")]}
        hit = b"oom 2\noom_kill 3"
        ordinary = b"oom 1\noom_kill 2"
        self.assertEqual(observe(hit, lock, {b"example"}),
                         dict(plain, oomLimitMiB=6144, compilerPackage=0))
        for bad in [{}, {"package": 1}, {"package": [None]}, {"package": [{"name": "example"}]}]:
            self.assertEqual(observe(hit, bad, {b"example"}), dict(plain, oomLimitMiB=6144))
        self.assertEqual(observe(ordinary, lock, {b"example"}), {"stage": "ordinary"})

    def test_only_fixed_stage_arguments_select_cargo_profile(self):
        fixed = ["test", "--frozen", "--tests", "--no-run", "--message-format=json", "--package", "shop"]
        config = ["--config", "profile.test.opt-level=0", "--config", 'profile.test.package."*".opt-level=0']
        for flags, options in [([], []), (["lean"], config), (["release"], [])]:
            # No manifests in this command-only fixture. Host Python can predate tomllib.
            with patch("sys.argv", ["-c", *flags]), patch.dict("sys.modules", tomllib=object()), \
                    patch.dict(guest["build"].__globals__) as env:
                calls = []
                env["compile_tests"] = lambda args: calls.append(args) or ['{"reason":"build-finished","success":true}']
                guest["build"]({"standalone": None, "package": "shop", "files": {}, "profile": "lean"})
                suffix = ["test", "--release", *fixed[1:]] if flags == ["release"] else fixed
                self.assertEqual(calls, [["cargo", *options, *suffix]])

    def test_check_measures_build_pressure_before_interpreting_diagnostics(self):
        request = '{"files":{},"standalone":null,"package":"shop"}'
        calls = []
        def capture(args):
            calls.append(args)
            return 101, ["PRIVATE"]
        limit = b"6442450944"
        events = sample(limit=limit) + sample(b"oom 2\noom_kill 3", limit)
        with patch("sys.stdin", io.StringIO(request)), patch("sys.argv", ["-c", "check"]), \
                patch.dict("sys.modules", tomllib=object()), patch.object(Path, "read_bytes", side_effect=events), \
                patch.dict(guest["main"].__globals__, capture=capture):
            self.assertEqual(guest["main"](), dict(plain, oomLimitMiB=6144))
        self.assertEqual(calls[0][-8:], ["check", "--profile", "test", "--frozen", "--tests",
                                         "--message-format=json", "--package", "shop"])

    def test_check_refuses_an_empty_or_partial_build_and_untrusted_locations(self):
        request = {"package": "fixture", "files": {"Cargo.toml": "", "src/lib.rs": "fn f(){}"}}
        error = dict(reason="compiler-message", manifest_path="/work/Cargo.toml",
                     message=dict(level="error", code={"code": "E0308"}, message="PRIVATE",
                                  spans=[dict(file_name="src/lib.rs", is_primary=True, line_start=1)]))
        end = json.dumps(dict(reason="build-finished", success=False))
        def check(code, lines):
            # tomllib is present in the pinned guest, optional on the host.
            with patch.dict("sys.modules", tomllib=object()):
                return guest["checked_targets"](request, code, lines)
        success = json.dumps(dict(reason="build-finished", success=True))
        self.assertEqual(check(101, [json.dumps(error), end]),
                         dict(stage="diagnostics", errors=[(1, 1, "E0308")]))
        for code, lines in [(0, [success]), (0, [json.dumps(error), success]),
                            (101, [end]), (101, [json.dumps(error)]),
                            (101, [json.dumps(error), success]), (101, [end, end]),
                            (1, [json.dumps(error), end])]:
            with self.assertRaises((ValueError, KeyError)):
                check(code, lines)
        for file in ["../src/lib.rs", "src/missing.rs", "/tmp/file.rs", "Cargo.toml"]:
            error["message"]["spans"][0]["file_name"] = file
            with self.assertRaises(ValueError):
                check(101, [json.dumps(error), end])

    def test_check_registry_observation_needs_an_unreadable_locked_source(self):
        root = "/cargo/registry/src/index/dep-1.0.0/"
        msg = dict(manifest_path=root+"Cargo.toml", target={"src_path": root+"src/lib.rs"})
        lock = '[[package]]\nname = "dep"\nversion = "1.0.0"\nsource = "registry+example"\nchecksum = "abc"'
        parser = SimpleNamespace(loads=lambda text: {"package": [{"name": "dep", "version": "1.0.0"}]})
        with patch.dict("sys.modules", tomllib=parser), patch.dict("os.environ", CARGO_HOME="/cargo"), \
                patch.object(Path, "resolve", lambda path, **kwargs: path), \
                patch.object(Path, "is_file", return_value=True), patch("os.access", return_value=False) as access:
            self.assertEqual(guest["unreadable_source"](msg, lock), 1)
            for other in ["", lock+"\n"+lock]:
                with self.assertRaises(ValueError):
                    guest["unreadable_source"](msg, other)
            access.return_value = True
            with self.assertRaises(ValueError):
                guest["unreadable_source"](msg, lock)
            access.return_value = False
            msg["target"]["src_path"] = "/work/src/lib.rs"
            with self.assertRaises(ValueError):
                guest["unreadable_source"](msg, lock)

    def test_replay_binds_the_skipped_subset_even_when_counts_match(self):
        def replay(ignored):
            def capture(args, cwd):
                if "--list" in args:
                    names = [ignored] if "--ignored" in args else ["first", "second"]
                    return 0, [name + ": test" for name in names]
                self.assertIn("--include-ignored", args)
                return 0, ["running 2 tests", "test first ... ok", "test second ... ok",
                           "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s"]

            with patch("sys.stdin", io.StringIO('{"checkIgnored":true}')), \
                    patch.dict(guest["main"].__globals__, capture=capture,
                               build=lambda _: {("lib",): ("exe", "/work")}):
                return guest["main"]()

        first, second = replay("first"), replay("second")
        self.assertEqual(first["signature"], second["signature"])
        self.assertNotEqual(first["control"], second["control"])
        self.assertEqual(first["control"], guest["signature"]([[("lib",), {"first": "ignored", "second": "ok"}]]))
        self.assertEqual(replay("unexpected"), {"stage": "collectionUnavailable"})

    def attempt(self, readings):
        # Exercise the fixed guest's request handler with no external commands.
        with patch("sys.stdin", io.StringIO('{"files":{"x.rs":""},"standalone":"x.rs"}')), \
                patch.object(Path, "open", return_value=io.StringIO()), \
                patch.object(Path, "mkdir"), patch.object(Path, "read_bytes", side_effect=readings), \
                patch.dict(guest["main"].__globals__, capture=lambda args: (1, ["PRIVATE oom_kill 1"])):
            return guest["main"]()

    def test_build_requires_both_increments_at_the_same_limit(self):
        both = b"high 0\noom_kill 3\noom 2\n"
        for size in (2048, 6144):
            limit = str(size << 20).encode()
            self.assertEqual(self.attempt(sample(limit=limit) + sample(both, limit)),
                             dict(plain, oomLimitMiB=size))
        for end in [sample(), sample(b"oom 2\noom_kill 2"), sample(b"oom 1\noom_kill 3"),
                    sample(both, b"6442450944"), sample(both, b"max"), sample(both, b"1024"),
                    sample(b"oom 2"), sample(both + b"oom 3"), sample(b"oom -2\noom_kill 3"),
                    sample(both, group=b"0::/shared\n"), [PermissionError()]]:
            with self.subTest(end=end):
                self.assertEqual(self.attempt(sample() + end), plain)
        self.assertEqual(self.attempt([FileNotFoundError()] + sample(both)), plain)

    def test_success_never_uses_an_oom_diagnosis(self):
        compile_tests = guest["compile_tests"]
        with patch("os.statvfs", side_effect=PermissionError()), \
                patch.dict(compile_tests.__globals__, capture=lambda args: (0, ["ok"]),
                           memory_sample=lambda: None):
            self.assertEqual(compile_tests([]), ["ok"])

    def test_build_space_requires_a_fresh_volume_and_a_failed_command(self):
        def volume(size=1024, free=None):
            blocks = size * 256
            available = blocks if free is None else free
            return SimpleNamespace(f_blocks=blocks, f_frsize=4096, f_bavail=available, f_bfree=available)

        def run(start, end):
            with patch("os.statvfs", side_effect=[start, end]):
                return self.attempt(sample() + sample())

        for size in (1024, 3072):
            threshold = volume(size).f_blocks // 100
            for free in (0, threshold):
                self.assertEqual(run(volume(size), volume(size, free)), dict(plain, lowSpaceLimitMiB=size))
            self.assertEqual(run(volume(size), volume(size, threshold + 1)), plain)
        for start, end in [(OSError(), volume(free=0)), (volume(), PermissionError()),
                           (volume(), volume(3072, 0)), (volume(), volume(free=-1)),
                           (volume(512), volume(512, 0)), (volume(free=40), volume(free=0))]:
            self.assertEqual(run(start, end), plain)
        with patch("os.statvfs", side_effect=[volume(), volume(free=1)]):
            self.assertEqual(self.attempt(sample() + sample(b"oom 2\noom_kill 3")),
                             dict(plain, oomLimitMiB=2048, lowSpaceLimitMiB=1024))
        with patch("os.statvfs", side_effect=[volume(), OSError()]):
            self.assertEqual(self.attempt(sample() + sample(b"oom 2\noom_kill 3")),
                             dict(plain, oomLimitMiB=2048))


if __name__ == "__main__":
    unittest.main()
