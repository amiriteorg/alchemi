# ADR 0094 — Explicit asyncio support for selected pytest files

A project can define coroutine tests and fixtures that rely on automatic
asyncio handling. The [selected test runner](0093-selected-python-tests.md)
omits project configuration and disables third-party plugin autoload. In
that environment pytest can collect a coroutine and report a failure
without executing its assertions.

## Operator controls

Allow `--pytest-asyncio` only with `run-tests --framework pytest`.
The operator selects a pinned image containing the plugin. Never infer
the flag from a manifest, install packages during a test or accept a
plugin name from the request. The optional `asyncio` stage of
[the pytest fixture](../../tools/pytest.Dockerfile) adds pytest-asyncio
1.5.0 (Apache-2.0) for coroutine and async fixture execution. The
wheel digest is pinned. The standard image remains available separately.

Import the fixed module under isolated Python before adding the project
or its optional import root to the search path. Pass that module directly
to pytest. Require registration, auto mode and a default fixture event
loop scope of function at collection. Plugin autoload stays disabled.
Project hooks still execute in the isolated guest. Neither the plugin nor
these checks establish that project tests are trustworthy.

## Compatibility and interpretation

The optional v1 report and guest request field `pytestAsyncio` is true
only when requested. Omit it otherwise. In that case the selection ID
and guest digest retain their existing inputs. When enabled append a
single mode marker after any fixture pairs in both digests. A worker
that ignores the flag returns the old digest. Discard that observation.
Refresh prebuilt workers before enabling this mode.

A missing plugin or invalid observation yields an unverified file and
exit 2. A wrong expectation must still fail twice, and skips cannot
pass. Compare both attempts with the same pinned revision, file set,
image, fixture pins, import root and minimum count. Check that the
collected IDs match before interpreting a change in outcome. This mode
does not extend full-suite gates, challenge, repair or MCP execution.

Run `make check-pytest-asyncio` with the socket and both images described
in the [CLI guide](../../README.md#run-selected-python-tests). The live
control covers a project package shadowing the plugin, missing support,
a deliberately wrong assertion, an async fixture and a skipped test.
