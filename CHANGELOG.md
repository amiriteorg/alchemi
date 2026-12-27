# Changelog

## 0.2.0 (unreleased)

Read [what to know before you upgrade](docs/0.2.0.md#before-you-upgrade).

- [Gate work that several agents build in parts](docs/gate.md). `alchemi gate`
  passes or fails a commit and gives each new finding to the part that
  introduced it, with a command that reproduces it. The ID stays the same on
  the integrated branch and in later steps.

- [Check what the parts agreed on](docs/gate.md#check-what-the-parts-agreed-on).
  With `--plan`, the gate also reports an import of another part's private file,
  a placeholder that nobody replaced and a contract that its tests never run. The
  [Arena](docs/arena.md#rules-for-agent-teams) lists how often each of these
  rules is wrong, and `alchemi arena run --parts` replays two recorded team runs.

- [Keep a private file private](docs/gate.md#keep-a-private-file-private) when the
  run is over. `alchemi rules boundary` turns an accepted import into a local
  rule for its file, or for the names that a part added to a shared one.

- [Check many parts at once](docs/gate.md#check-many-parts-at-once).
  `alchemi serve` keeps the base in memory, so only the first part reads it.
  Its memory has a limit, and a run without a working server decides by itself.

- [Keep credentials out of test output](docs/gate.md#keep-credentials-out-of-test-output).
  `alchemi redact` puts the place of each credential that a change holds where
  a test printed its value, also when the test runner cut it short.

- [Run checks inside the machine](docs/enclosing-vm.md) that an agent works in.
  With `--sandbox-backend enclosing-vm`, browser journeys, HTTP scenarios,
  examples and tests need no Docker there. They see neither the network that the
  machine lacks nor the expected answers, and leave no process or file.

- [Put Alchemi into a machine's image](docs/enclosing-vm.md#build-the-image)
  without an engine or a network. `tools/vm_template.py` adds a static release to
  a saved image, both by their digests, and lists every file and package in it.
  Its `check` names whatever somebody changed since.

- [Close a finding only with evidence](docs/decisions/0233-repair-evidence.md).
  The gate refuses a repair that deletes, skips or loosens a test, changes the
  review settings or hides the file, and names what to restore.

- Leave [empty handlers with a reason](docs/decisions/0253-reasons-in-handlers.md)
  alone. A comment has to say more than "ignore this", and Python's
  `except FileNotFoundError: pass` around one `unlink` needs none. In the gate a
  comment doesn't close a finding that an agent already got as a task.

- Follow [code that moved](docs/decisions/0254-moved-code.md). A review used to
  report every name and test that a file no longer has, also if the file was only
  moved or split. It now looks where an import of the old path leads, and in the
  other files that the change touched.

- Let a project [drop a name that nobody can miss](docs/decisions/0255-names-nobody-misses.md).
  A helper that only a private project used can go with its last user. A name that
  another project can install, that a framework may call or that still comes up in
  any file is a finding as before.

- See [what a review says about merged pull requests](docs/arena.md#merged-pull-requests).
  The Arena replays 524 of them and lists each finding with the reason why
  somebody should act on it or not.

- See [a new problem that replaces an old one](docs/decisions/0231-finding-identity.md)
  in the same file. Reviews used to compare counts, so fixing one empty catch
  block hid the next. Moved, renamed and reformatted code no longer counts as new.

- Follow [imports of a folder](docs/decisions/0238-folder-imports.md) such as
  `from '..'`, also through the `main` file of its `package.json`. Modules behind
  them no longer count as untested, and a deleted index is reported.

- Follow a dynamic import with a comment for the bundler or with backticks, such
  as `import(/* webpackChunkName: "cart" */ './cart')`. A new one that leads to
  no file is reported.

- Follow [path aliases and workspace packages](docs/decisions/0242-names-to-sources.md)
  such as `@/lib/price` and `@shop/price` to their sources, in npm, Yarn and pnpm
  workspaces and through TypeScript project references. Tests behind such a name
  count for the code they reach, and a deleted module is reported.

- Review projects that [link to shared sources](docs/decisions/0241-linked-sources.md).
  One symbolic link with the name of a source, or a submodule such as
  `vendor/three.js`, used to stop the whole review. Imports now lead through a
  link to the file behind it. A new link to something unread is a finding.

- Review [large projects](docs/decisions/0234-large-files.md) sooner. A review
  of one commit in a TypeScript monorepo of 9,462 files takes 4.3 seconds
  instead of 19.5. One large file no longer puts the whole review on a single
  thread, and the check for focused tests stopped looking up every call.

- Finish a review [whatever one file contains](docs/decisions/0239-one-file.md).
  Sixteen bytes of broken code in a `.tsx` file kept earlier versions busy
  without end. Alchemi now gives up on such a file, names it and reads the
  rest. Findings in deeply nested code no longer take minutes either. Other
  broken code could fill the memory of the machine. The parser now stops at
  1 GiB for one file, and Alchemi names it.

- Finish a review with [local rules](docs/decisions/0052-rule-compiler.md) when
  a file does not parse. One such file used to stop it without a word about
  which one. A rule for web code also no longer reads Rust files.

- [Leave vendored code out of a review](README.md#leave-out-vendored-code)
  with `--exclude`, and review larger projects with `--large-snapshot`.
  The report lists what was not read and how many files changed there. CI, the
  [Action](packages/alchemi-action/README.md#leave-out-vendored-code) and
  [`alchemi-flow`](docs/agent-flow.md#leave-out-vendored-code) take the same
  paths. Incomplete scans and inventories now name the files they could not
  parse, and a review names a file that is too large or no UTF-8 text.

- Read [more valid JavaScript and TypeScript](docs/decisions/0240-grammar-gaps.md),
  such as `import('./a').B` in a type, `<label for="a">`, `Tea & honey` in an
  element and Effect SQL queries. One such form used to leave the whole file
  unread and the review incomplete. Of 2,794 files like that in a test with
  102,174, only 645 are left, most of them with Flow types. Wrong syntax
  still leaves the review incomplete.

- Review [Rust packages, errors and unsafe code](docs/decisions/0247-rust-packages.md)
  with seven new rules. They find features that nobody declares, code that only
  compiles because another package of the workspace turns a feature on, failures
  that end a library or that nobody learns of, and unsafe code without a reason.
  Old findings don't count in a review. An inventory with too many findings now
  names the folder that has most of them. `alchemi arena run --cargo` checks the
  rules with 23 planted defects, and the
  [Arena](docs/arena.md#rust-projects-that-were-new-to-the-rules) lists how often
  they were right in 165 projects that they had never seen, and what they missed.

- Read [more valid Rust](docs/decisions/0246-rust-grammar-gaps.md), such as an
  attribute on a value, `T: Copy +` or `a as usize <= b`. Earlier versions left
  1,852 of 43,175 files unread in a test, and now it is 82. Most of these are
  templates or tests for odd code. Nested code in such a file can also no longer
  end the program.

- [Onboard coding agents](docs/agent-flow.md) with project instructions,
  a fresh local review before each PR and optional push and GitHub checks.
  Agents can use private project inboxes or scan the current commit offline.

- [Keep an agent's inbox current](docs/github-app.md#keep-project-agents-up-to-date)
  across GitHub App scans. Give each project a private path for its own
  branch and PR reviews. Closed PRs disappear on the next completed scan.

- [Run a private GitHub App](docs/github-app.md) on your own host.
  Review selected repositories and open PRs with short-lived read access.
  Get a local inbox and a separate brief for each reviewed PR.

- [Require specific repositories and a fresh scan](docs/triage.md#require-repositories-and-a-fresh-run)
  in the offline inbox. Catch missing projects even when they were absent
  from the previous scan too.

- [Review small changes in large projects](docs/decisions/0223-paired-syntax.md)
  faster by parsing unchanged files once. Alchemi still checks dependencies
  and affected tests against both revisions.

- Speed up [larger source reviews](docs/decisions/0222-parallel-review.md)
  on multicore machines. Up to four workers analyze files before Alchemi
  links imports and selects affected tests.

- [Review findings across repositories](docs/triage.md) offline. Compare
  two scans, find security flags, gate CI on increases and copy a focused
  agent task without sharing the full report.

- [Schedule organization checks](docs/checker.md) and give agents stable
  identifiers for test problems across commits without logging paths.

- [Check committed files for secrets](docs/quality.md#check-committed-files-for-secrets)
  with a pinned local Gitleaks image. See locations without matched values
  and distinguish a clean report from an unavailable scan.

- Check a whole Git commit with [`alchemi quality`](docs/quality.md).
  See web security findings even on an unchanged branch. The product
  profile separately checks requirements and repeated project tests.

## [0.1.0](https://github.com/amiriteorg/alchemi/releases/tag/v0.1.0)

- Connect an agent when a changed Python test input prevents a scheduled
  challenge. The agent can see which checks remain unverified and whether
  the independent contract passed.

- Catch focused Jest tests written with bracket access, parameterized
  tables, `fit`, `fdescribe` and explicit aliases. The scanner matched 25
  of 26 labeled sites in the [Jest benchmark](docs/arena.md), up from four.
  To catch the remaining `context.only()` case, [declare the global
  alias](README.md#declare-jest-global-aliases) in version 2 of
  `.alchemi.toml`. Git review now validates the base configuration and
  applies its aliases to both revisions.

- See what the reviewer misses in the [Arena report](docs/arena.md).
  Run `alchemi arena run --jest --observations` offline to compare focused
  test detection against all 39 examples from eslint-plugin-jest.

- Schedule static reviews of open Forgejo pull requests from a trusted host.
  Keep reports private by default or opt in to one updated comment and a
  commit status per review.

- Agents now reject test gaps that cite missing or duplicated contract
  examples. The same check applies before and after generating regression tests.

- See which tools your agent requested in the current MCP session.
  Enable `--session-usage` and call `alchemi_session_usage`. Counts include
  refused requests and reset when the server restarts.

- Send complete default-branch inventories to GitHub code scanning with
  the Action's optional `code-scanning` input. Delivery status is separate
  from the review verdict.

- Find Rust tests that can return success before checking a result.
  Review the guard with `testing.early-success` and run
  `alchemi arena run --rust` to measure both Rust test advisories.

- Compare two Python test bundles at one commit with `--test-baseline`
  and `alchemi_test_changes`. Agents can spot new failures and lost
  coverage even when the total failure count falls.

- Review up to 256 Python test files in one pinned `--test-bundle`.
  Use `alchemi_test_prerequisites` to find missing inputs shared by
  several tests while keeping input names private.

- Find Python test files omitted from a selection with `test-inventory`
  and `alchemi_test_inventory`. Agents can compare operator, scheduled
  and integration reports independently.

- Profile one committed unittest file with `run-tests --profile-unittest`.
  Agent reports highlight repeatedly slow lines and preserve incomplete
  results at the original deadline.

- Review up to 64 pinned test reports together. `alchemi_test_actions`
  ranks incomplete runs, failures and coverage gaps and shows the
  complete selection totals on every page.

- Retry interrupted integrations and Rust jobs when their approved images
  return, even if the worker already wrote an inconclusive report.

- Connect agents to fresh monitor handoffs during Docker image outages.
  Agents can see independent results and which checks remain unverified.

- Back up pinned Docker images for a monitor plan and verify the archives
  offline. Operators can restore missing IDs on a matching Linux platform.

- Stage explicitly pinned `.jsonl` event streams for selected Python
  tests. The manifest, guest and MCP reader preserve the original digest.

- Read ranked investigations with `alchemi_python_actions` from pinned
  reports without a scheduled inbox. Agents can distinguish selected
  pytest ranges and see when one failing case changes location.

- Isolate slow pytest cases with `--compare-memory` and `--pytest-range`.
  The read-only agent reports both limits and distinguishes incomplete
  evidence from a repeated recovery.

- Compare selected pytest lines across two local images with
  `--pytest-range` and `--pytest-suite-id`. Each guest checks the full
  collection first. Agents see the exact scope of the comparison.

- Compare Python tests with and without executable temporary helpers
  using `run-tests --compare-generated-helpers`. Share repeated case
  transitions and the original failures through read-only MCP reports.

- Compare candidate tests across a committed PR with `test-plan --target`
  or `alchemi_pr_test_plan`. Include removed tests and changed Swift files.
  Recover Swift products using a local variable named `each`.

- Share one pinned Cargo check through `rust-check-read` and the read-only
  `alchemi_rust_check` tool. Surface compiler locations and build guidance
  alongside independent scheduled results.

- Check Cargo test targets in two offline guests with `rust-check`.
  Locate repeated type errors and unreadable registry sources while
  keeping test execution unverified. When both checks hit the memory
  limit, report a matching locked dependency observed during large
  compiler memory spikes.

- Flag silent omissions in Python loops and challenge a selected list append
  with `test-challenge --first-append-only --at FILE:LINE`. Prove a regression
  test for a missed result and share the evidence with a coding agent.

- Give a coding agent the full static PR review with
  `--autopilot --pr NUMBER --pr-review`. Page through new findings, affected tests and
  growth at the reviewed commits without giving the agent forge access.

- Find Python tests that inspect source or import code in a subprocess
  with `alchemi ci --growth-test-hints`. Follow test locations from the
  PR summary without giving static references credit for execution.

- Set per-repository source growth limits in `alchemi ci` and the GitHub
  Action. Identify modules that lost test imports and keep the original
  review verdict alongside the growth decision.

- Observe project monitor timings and outcomes with `--otlp-port`.
  Metrics and traces go to a local OpenTelemetry Collector only when
  enabled. Collector failures leave review verdicts intact.

- Deliver pinned Python regression results through `alchemi-agent`
  and MCP. Inspect both revisions, failing lines and suggested next
  steps without granting the agent a test runner.

- Check whether new Python tests detect a regression with
  `run-tests --regression-against`. Compare the same tests on two
  pinned implementations and report repeated assertion failures.

- Prioritize eligible findings outside the hourly sample with
  `alchemi-agent --autopilot --inventory --feedback-template FILE`.
  Connect with `--inventory --feedback FILE` to page through ranked
  actions in `alchemi_next`. Existing sampled feedback remains supported.

- Flag JavaScript and TypeScript tests that accept equal snapshots before
  parsing them. Agent briefs suggest invalid inputs and valid controls
  to check whether the test can pass after a failed read.

- Attach reviewed test results and Python comparisons to local, hourly
  and scheduled agent configurations with `tools/alchemi-agent`.
  Setup verifies the reports before writing JSON or Codex settings.

- Give agents pinned Python image and memory comparisons with
  `--python-comparison`. Inspect repeated outcomes in MCP and get one
  investigation per file without granting execution access.

- Use `run-tests --compare-memory 1024` or `2048` to investigate Python
  failures under a second Docker memory limit. Keep the original result
  alongside repeated test outcomes and guest memory observations.

- Compare committed Python tests across two local Docker images with
  `run-tests --diagnose --compare-image`. See how many skipped cases
  pass or fail on the second image while keeping both verdicts.

- Group skipped pytest cases by phase and source line with
  `test-strengthen --pytest-skip-sites` during full adoption checks.

- Recheck current files under the reviewed commit's rules with
  `alchemi inventory --working`. Hourly agents can opt in with
  `--working-inventory` and compare counts after each edit.

- Replay every static finding at a local commit with `alchemi inventory`.
  Add `--inventory` to hourly agent setup for filtered, read-only MCP
  pages beyond the twelve sampled tasks.

- Use private reviewer decisions to rank hourly branch advice in
  `alchemi_next`. The optional feedback file expires on a changed commit.
  The original findings and verification gates are unchanged.

- Reject Semgrep exports with skipped rules or inconsistent declared
  targets in `scan` and `audit`. Repository checks require fresh JSON
  from file-based scanners and retain finding counts on partial runs.

- Flag paired Rust test readings where a failed second read can make a
  minimum decrease check pass. Static Git reviews and agent briefs
  report the fallback line with a regression check. This advisory can
  produce review exit 1 and leaves runtime evidence unchanged.

- Connect an agent to a single hourly project or PR review with
  `tools/alchemi-agent --autopilot`. Setup tests the read-only MCP
  connection and follows fresh reports at the same path. Preserve
  mixed-case GitHub names and rule IDs in client output schemas.

- Gate private regression proposals on two full pytest runs per snapshot
  with `--check-proposal-suite`. The worker requires both project and
  operator opt-ins. Upgrade the inbox and MCP readers before enabling
  the new aggregate reports. Existing plans retain their behavior.

- Locate new and recurring pytest failures after adopting a regression
  with `--pytest-failure-lines`. This optional private report compares
  test identities and keeps the full suite verdict.

- Compare default pytest results before and after adopting a regression
  with `test-strengthen --verify-pytest-discovery --verify-pytest-suite`.
  The opt-in comparison checks every original identity and phase twice.

- Distinguish Rust runs that reach the host deadline from unavailable
  runners. The inbox and agent show the time limit when both attempts
  reach it in the same phase and image. Upgrade readers before the CLI.

- Connect a read-only agent while a worker requests a new Rust approval.
  Keep independent contract results available. Setup also verifies Rust
  replay counts and build resource warnings on approved handoffs.

- Report nearly full temporary Rust build volumes in failed attempts.
  Workers and agents flag repeated storage pressure separately from
  memory kills. Existing verdicts, budgets and approvals stay unchanged.

- Require pytest to find a generated regression before Alchemi offers
  the test. Use `test-strengthen --check-proposal-discovery` or opt in
  through the private worker plan and `--py-proposal-discovery`.

- Inspect skipped Rust tests with a separately approved `--check-ignored`
  replay. Agents see the expanded outcome alongside the default result.
  Use `--release-build` for Cargo tests that require the release profile.

- Try `rust-test --lean-build` for a separately approved Cargo run with
  one job and reduced optimization. Agents now see which image recorded
  repeated memory kills in a comparison. The offline inbox reports the
  affected build phase and limit.

- Check whether pytest discovers a committed regression test with
  `test-strengthen --verify-pytest-discovery`. Verify that collection
  keeps every original case and the new case catches the mutation.

- Generate and verify a regression test beside an approved Python test
  with `test-strengthen --test-directory`. Autopilot accepts a directory
  in the regression plan and both agent readers show how to verify it.

- Check a monitor's pinned Docker images locally with `--check-images`.
  Unavailable inventories and unlisted images are visible in affected
  agent handoffs. The monitor retries those projects on recovery.

- Generate a Linux user service with `--systemd-unit`. Its worker holds
  kernel locks so a restart can publish fresh agent reviews after a crash.
  Installation and activation remain explicit.

- Run `tools/autopilot-watch.mjs` to monitor approved public projects,
  test changed branches in isolation and refresh read-only agent reviews.
  Unchanged projects keep their original evidence until the next refresh.

- Opt in to `--rust-follow-inputs` to rerun an approved Rust plan after
  unrelated default branch changes. Alchemi compares all staged paths
  and bytes, runs fresh tests and reports both commits to agents.

- Autopilot can run a pinned Rust guard comparison with
  `--rust-comparisons`. The private queue and MCP inbox show both
  outcomes and point agents to the guards that changed.

- Compare early returns in the same Rust tests across two pinned images
  with `rust-test --compare-image`. Agents can read a reviewed result
  through `alchemi_rust_comparison` without access to Docker.

- Run pinned Rust tests alongside project contracts with `--rust-suites`.
  The private queue and MCP handoffs flag tests that return before
  their assertions and request fresh approval when the commit moves.

- Operators can verify a committed Python regression test against the
  original missed mutation with `test-strengthen --adopted-head` and
  `--diff-id`. The inbox and MCP guide agents to this check when a
  matching private proposal is available.

- Autopilot batches can use `--recheck-moved` to review a moving branch
  once more before publication. Stable projects keep their test results.

- Autopilot batches can refresh one private path per GitHub repository
  with `--handoffs --agent-directory`. Connected agents pick up the next
  review without a restart or access to other projects' results.

- Compare a passing Python integration with a single earlier fixture
  or shell helper. `run-tests --prior-input` and private Autopilot
  comparisons keep the current test suite fixed. Project agents can
  see which test lines failed and which revision supplied the input.

- Private Autopilot batches can isolate a Python integration dependency
  by changing one setting per trial. Project agents see repeated counts
  and affected lines without receiving the worker plan or fixture names.

- Autopilot can generate a private regression test for the first missed
  Python mutation. Agents receive the proof and diff ID. The operator
  keeps the patch. `test-strengthen --format bundle` exports both from
  one run.

- `tools/alchemi-agent` verifies an offline MCP connection and generates
  JSON or Codex TOML for one Git checkout. Optional handoffs are tied
  to the reviewed GitHub repository ID across updates.

- Multi-project batches can run pinned Python integrations. The queue
  and project agents receive repeated counts and failure locations.
  The integration plan and its input manifest stay on the worker.

- A separate Autopilot job can repeat up to four selected Python files
  at an approved commit. Agents see changed test sets, skips and failures
  alongside the original checks without gaining execution privileges.

- MCP agents can read several operator test reports for one commit
  with `--test-evidence`. The inbox keeps scheduled results separate
  and flags differences in test collection, failures and skips.

- Selected Python tests can read pinned plugin descriptors, JavaScript
  scanner fixtures and a local `skills` link in Docker. Agents can inspect
  the results. Only the operator can repeat this run.

- `run-tests --generated-helpers` lets one committed Python test file
  create temporary executable programs in an offline Docker guest.
  Agents can read these results without gaining permission to rerun them.

- Selected Python tests can use an explicitly pinned `versions.env`
  fixture with numeric tool versions. Alchemi treats it as plain data.

- `alchemi test-input-impact` compares current Python tests with two
  reviewed versions of a single fixture or shell helper. It keeps
  existing approvals intact and reports which failures changed.

- `alchemi test-strengthen` proves a regression test for one missed
  Python mutation. JSON describes the controls. Only `--format patch`
  reveals the test and its inputs. MCP reports the operator option.

- MCP agents can read one project's private export with `--inbox-handoff`.
  `alchemi_next` prioritizes confirmed test gaps and flags changed input
  counts after a local Git comparison. Existing inbox flags still work.

- Add `--py-challenges` to an approved Python batch to send missed
  assertions to project agents. The private inbox shows the affected
  implementation line, example positions and a suggested test. A changed
  commit requires a fresh approval before another challenge.

- `alchemi test-challenge` checks whether a passing Python test selection
  catches a wrong answer on an independent contract example. Each trial
  identifies the implementation line and affected examples without
  exposing their values.

- Private agent handoffs now show repeated Python failures, locations
  and suggested checks for current and approved tests. Add
  `--compare-cases` to a `--py-suites` batch to count newly failing,
  recovered and persistent cases even when totals stay flat.

- `alchemi test-input-review` finds changed, missing and invalid pins
  before rerunning a Python suite. Operators can request differing paths.
  Agents can call `alchemi_test_inputs` for counts at the inbox commit.

- Use `--py-suites` on the batch job and operator queue to run pinned
  Python tests alongside contracts. Handoffs show the separate verdict,
  repeated counts, changed inputs and original assertion results.

- `--handoffs` on the batch job exports a private review per project.
  Run `alchemi-inbox --handoff /absolute/path` from the matching GitHub
  checkout for prioritized findings, test results and suggested checks.

- `ci --nightly --embedded-python` collects subprocess import locations
  for every Python module flagged for a missing test import in one pass.
  Add `--embedded-python` to file review batches and inbox queries to
  include these static hints in private agent reports.

- `trace-tests --embedded-python` and MCP `embeddedPython` locate
  imports in literal Python subprocess scripts. The agent inbox suggests
  this check for missing Python test imports. Results are static hints.

- `--file-review` on the batch job and agent queue groups findings by
  file, highlights repeated empty handlers and shows matching direct
  examples. Static findings and test results keep their original counts.

- `tools/autopilot-batch.mjs` scans and tests up to 20 public projects
  with one operator plan. The queue retains unavailable projects as
  warnings and withholds results when a branch moves during testing.

- `alchemi-inbox --queue` ranks default-branch work across projects.
  Check public GitHub tips or supply offline pins. Old test results
  stay out of an agent's queue when a branch advances.

- `workspace-review` compares a pinned workspace to a Git commit without
  running tests. Operators can request private paths. Agents get counts
  for dependency files, TypeScript configs and extra inputs.

- `command-test` v2 checks a Python generator against committed files in
  two fresh guests. Autopilot and MCP report counts of missing, unexpected
  and changed outputs for the reviewed commit and any proposed fix.

- `command-test --candidate` replays a private contract against two commits.
  It reports which examples recovered, still fail or regressed. Agents can
  read a pinned comparison alongside the original Autopilot result.

- Autopilot can run an approved command plan after a branch or PR scan.
  Agents see repeatable mismatches and incomplete attempts in `alchemi_inbox`
  and `alchemi_next` without receiving the private examples or Docker access.

- `alchemi command-test` compares a committed Node program's exit code,
  stdout and stderr with a private JSON contract in two fresh offline
  Docker guests per case.

- `alchemi_repo_health` shows recurring findings across distinct commits
  and flags changed measurements on the same revision. Export private
  Autopilot history with `tools/alchemi-health`. Optional confirmed defect
  labels supply escape rate, rule coverage and recurring AI mistakes.

- Rust build reports can identify an out-of-memory kill during compilation.
  Agents receive guidance when two independent builds confirm the same limit.
  The tests stay unverified.

- Autopilot can repeat approved Rust tests after a branch or PR scan.
  Agents can read the fresh result without Docker access and see when
  the new commit needs approval.

- Coding agents can inspect pinned Rust plans and test results, see
  early returns in their inbox and repeat the approved snapshot with
  a dedicated, opt-in Docker runtime.

- Scheduled workspace checks explain changed inputs in the agent inbox.
  Use `ci --workspace-diagnostics` with a pinned workspace for local
  counts. Rejected runs still exit 2 and leave behavior unverified.

- `rust-test --probe-returns FILE` checks whether native Rust tests
  reported success by exiting at their opening guard. Confirmed early
  returns and incomplete probes leave behavior unverified.

- `rust-test --package` supports a fixed `--large-build` budget for
  cold builds. Execution in this mode requires the matching snapshot ID.
  Standard plans, limits and reports stay unchanged.

- Cargo test plans and runs accept repeatable `--fixture PATH=SHA256`
  for committed JSON, CSV, TXT and TypeScript data. Standalone Rust
  checks still compile exactly one file.

- `alchemi rust-test` plans and repeats a locked Cargo package or a
  standalone Rust file in two offline Docker guests. Reports include
  test counts and fixed reasons. Ignored tests prevent a passing verdict.

- External Node function contracts can map scoped package names to staged
  source files with `nodeImports`. The mapping works without installing
  packages or copying workspace metadata into acceptance checks.

- Compare a candidate with its reviewed baseline using `--compare-cases`
  during Python test replay. Autopilot and MCP can show recovered,
  newly failing and persistent failures even when the totals stay equal.

- Selected Python test manifests accept pinned `VERSION` files and
  packaged `hooks/pre-commit` and `hooks/pre-push` shell sources.
  The guest stages the hooks as plain text without executable permissions.

- Selected Python tests can invoke reviewed launchers from a pinned
  Docker image using `imageTools`. Agent rechecks and scheduled selections
  preserve the launcher pins and reject changed inputs.

- Run Python contracts, WSGI handlers and unittest files under names
  such as `site`, `http` and `json` that can collide with interpreter
  modules. Check the loaded file against the requested path.

- Start agent sessions with `alchemi_next` to see up to five actions from
  the local comparison, Autopilot and scheduled checks. Each action includes
  a verification step. Stale briefs request a refresh.

- Compare Python tests with and without reviewed data pins using
  `run-tests --probe-fixture`. Show newly passing, newly failing and
  persistent failures in the agent inbox. Preserve both sets of results.
- Handle unittest methods named `test_case` when counting failures
  and skips under their parent test.

- Find repeated failures in a committed Python test with
  `run-tests --diagnose --failure-lines`. Agents can open the matching
  revision for both current and replayed tests.

- Replay original Python tests and helpers against proposed code with
  `run-tests --replay-from`, optionally in Autopilot and MCP. Show agents
  when current tests pass but earlier expectations fail.

- Schedule approved Python selections for a public project's default
  branch or one reviewed PR. Read fresh results in `alchemi_inbox`
  without giving the agent a Docker socket.

- Add `run-tests --diagnose-inputs` for repeated missing-file failures.
  The CLI and MCP can show matching committed paths and suggest next
  steps without automatically adding inputs.

- Support pinned Markdown, TOML and `.conf` fixtures and separately reviewed
  shell source files in selected Python tests and MCP rechecks.

- Let agents read pinned Python test reports with `alchemi_test_results`.
  Optionally repeat the selection or one listed file against a configured
  commit with `alchemi_recheck_tests`.

- Add `run-tests --diagnose` for repeated failure categories and
  troubleshooting guidance. Accept pinned YAML data in input manifests.

- Add `run-tests --input-manifest` to select Python source paths and
  pin larger committed data files and SVG assets for isolated tests.

- Add `run-tests --pytest-asyncio` for selected pytest files with
  async fixtures and tests. The default guest keeps plugin autoload disabled.

- Run selected unittest or pytest files twice with `run-tests`. Bind
  the selection to the current source snapshot and allow explicitly
  pinned data files from a Git commit.

- Add `test-plan` and the read-only MCP tool `alchemi_test_plan`.
  Group up to 256 files by nearest test and show unresolved paths.

- Resolve Python test imports through Hatch package roots in contract
  reviews and nightly CI. Keep manifests out of execution and replay.

- Link Swift calls such as `Size.area()` to static methods and simple
  extensions. Trace tests, inspect main actor calls and preview a local
  rule for the qualified name. Existing bare-call rules keep their scope.
  Refresh Swift index rows once when upgrading.

- Trace Swift calls across directories in explicit XcodeGen unit-test targets.
  The index refreshes older Swift rows and marks eligible top-level declarations
  with `swiftModule`. Test paths remain static candidates.

- Recognize Swift casts of parameters named `any`, initializer assignments
  to `yield` and member assignments through locals named `weak` in the
  index, specialist checks and test traces.

- Find Python tests through explicit Hatch wheel package directories and
  literal module-level `sys.path.insert` calls. Refresh older Python index
  entries on the next run. Static links leave behavior unverified.

- Find a shortest static path from each candidate test to a source file
  with `alchemi trace-tests . --focus FILE` or `alchemi_trace_tests`
  over MCP. The CLI can also read a local commit with `--head REV`.

- Trace imports through explicit local workspace dependencies and package
  exports in Git review, the index, specialist checks and pinned npm runs.
  Changes to manifests refresh the links even when source files stay the same.

- Recognize TypeScript generic calls with `typeof import("./module")`.
  Preserve test selection findings and skip spurious comparison mutations.
  Refresh existing TypeScript index entries on the next run.

- Run `challenge --head REV` directly against a reviewed commit.
  Sample a specific line with `--at FILE:LINE` and supply pinned
  npm inputs with `--workspace PLAN`.

- Test one reviewed PR with `autopilot-checks.mjs --pr NUMBER`.
  Read its isolated results with `alchemi-inbox --pr NUMBER --tests`
  or a matching pair of MCP exports.

- Follow Python tests that load a module from a literal file path with
  `importlib.util`. Match the loader to the module and refresh older
  Python index entries automatically.

- Read a single private PR review with `alchemi-inbox --pr NUMBER`.
  Check the target with `--target SHA` and pass the same brief to MCP
  to compare local edits with the reviewed PR head.

- Add `--pull-repo NAME` to Autopilot and one-off GitHub scans to
  review open PRs and drafts with private per-PR agent briefs. Check
  the target branch and PR tips again before publishing local results.

- Let a coding agent compare a focused commit with the inbox's original
  browser failure through the opt-in `alchemi_verify_page_fix` tool.
  Pin the plan before execution with `alchemi render --plan-sha256`.

- Compare a committed page change with the failing plan revision using
  `alchemi render --verify-fix --head`. Inspect both sets of repeated
  browser results in one JSON report.

- Read scheduled browser results with `alchemi-inbox --render` locally
  or over SSH. Compare the exact report with a previously approved
  digest without changing the MCP configuration.

- Schedule offline generated-page checks with `tools/autopilot-checks.mjs
  --plan`. Use `alchemi render --head` and an explicit `followFiles`
  list to check revised web assets while keeping generator inputs pinned.

- Share a reviewed generated-page report with `alchemi_inbox` using
  `--inbox-render` and `--inbox-render-sha256`. Show repeated viewport
  findings and local repair guidance alongside static review.

- Verify self-contained pages produced by a committed Python script
  with `alchemi render`. Require byte-identical output from two isolated
  renders and matching journey outcomes in fresh browsers.

- Generate a reviewed list of committed workspace inputs with
  `alchemi workspace-plan`. Run pinned nightly npm checks in a
  preprovisioned Docker image and expose the plan digest to agents.

- Diagnose missing tools in failed nightly npm checks using two clean
  guests. Surface the evidence in the digest and agent inbox while
  preserving the original failure and exit code.

- Show scheduled test results in the MCP inbox for the exact reviewed
  commit. Distinguish case failures from project check failures and
  withhold stale results without losing static feedback.

- Run isolated acceptance checks on the exact public commit reviewed
  by Autopilot. Use `alchemi-inbox --tests` for repeated failures and
  passing checks, separately from suggested fixes.

- Recognize web end-to-end inputs, Cypress files and Node test names
  when tracing affected tests. Keep TypeScript declarations out of test
  reachability and protect these files from automated repair.

- Connect a private Autopilot brief to the MCP server. Agents can see
  the last scan alongside new findings and affected tests in a checkout
  without receiving server credentials.

- Run hourly read-only reviews of a GitHub account or organization on
  Linux. Compare against previous commit pins and give coding agents a
  short list of findings, proposed fixes and checks tied to their checkout.

- Fix false parse errors on TypeScript tagged templates with type arguments
  such as `rows<Row[]>` followed by a template literal. Scans and indexing
  keep the original locations of findings and calls.
- Inspect individual Arena findings with `--observations` and benchmark
  Node and Python fixes against additional examples with `--repairs`.
  CI checks all three suites and the recorded measurements.
- Review selected GitHub repositories or all visible active originals from
  a self-hosted job. Keep per-commit reports local and optionally run a
  trusted acceptance contract twice for each named project.
- Check iOS button transitions with a separate no-tap control and audit
  launch-screen accessibility using `xcode-test --journeys`. Require the
  generated cases on each selected simulator and both attempts.
- Deliver verified repairs to a new GitLab or Forgejo branch and optionally
  open a stacked review. The separate job uses private `fix --format git-pack`
  output. Autopilot controls now accept nested GitLab project paths.
- Review GitLab and Forgejo changes in trusted self-hosted jobs. Preview
  offline or opt into one bot-owned comment and a commit status. JSON,
  SARIF and the full digest stay in local job storage.
- Verify a repair at a pinned commit with `alchemi fix`. The optional
  GitHub adapter can create a separate branch or stacked PR after proof.
  Inspect, pause and resume delivery with `alchemi autopilot`.
- Track a repeatedly flaky native test with `alchemi quarantine` and
  opt in to CI rechecks with `--quarantine`. The raw review stays visible
  and a separate JSON artifact records any gate exception.
- Reproduce a failed CI outcome locally with `alchemi triage` and opt-in
  `alchemi_triage_ci` over MCP. Nonzero CI runs with isolated comparisons
  now include the SHA-256 of `review.json` in the Markdown summary.
- Find the earliest repeatable failure across up to 32 local first-parent
  steps with `alchemi bisect` or the opt-in `alchemi_bisect` MCP tool.
  Check a single contract outcome or a configured Node or Python suite.
- Catch regressions hidden by changed assertions in local review, CI and
  MCP. With both native suites passing, replay recognized test edits from
  the base against the proposed code twice. Upgrade the CLI and MCP server
  together for the optional `comparison.testReplay` evidence.
- Trace generated TypeScript imports and Cargo test dependencies in static
  review, CI and the index. Changes to build metadata refresh cached links.
  Static snapshot IDs can change. Rerun inspection before compiling rules.
- Inspect a built iOS app or IPA with `alchemi app-store-check` or the
  opt-in `alchemi_app_store_check` MCP tool. Review packaged purpose strings,
  privacy declarations and structural signing metadata in JSON or CLI SARIF.
- Repeat XCTest and Swift Testing suites in fresh macOS guests with
  `alchemi xcode-test`. Compare outcomes across simulators and enforce
  test counts, UI coverage and duration limits. Rebuild and pin the
  optional VM worker to use the new command.
- Compile accepted specialist findings into local Tree-sitter rules with
  positive and negative examples. Apply base rules in Git review and CI,
  preview new rules over stdio and scan repeats offline. Re-run inspection
  for route IDs, which now include the chosen middleware.
- Set optional browser journey limits for script time, layout time and count,
  blocking resources, local asset bytes and recorded interaction time. Review
  measurements alongside accessibility findings in HTML, text, JSON and MCP.
- Run `alchemi ci` for committed reviews or nightly inventories with a
  Markdown digest, JSON and SARIF. The optional GitHub Action annotates
  the job and can maintain one PR comment without editing code.
- Report strict concurrency and other Swift warnings from an isolated
  SwiftPM or Xcode build. Optionally analyze its index with Periphery or
  import a saved JSON report on any platform.
- Select Docker, rootless Docker, Kata or an experimental Apple silicon
  VM at startup. Preserve default Docker snapshots and bind new proof
  to the selected backend. Add a live backend conformance check.
- Inspect linked functions across web, Python and Swift with four static
  passes, paired citations and optional local triage. Run
  `alchemi arena run --specialists` to check the labeled examples.
- Run `alchemi index` with an external SQLite cache to trace web, Python and
  Swift definitions, imports, calls, route handlers and affected tests.
  Repeated runs reuse unchanged syntax and refresh cross-file links.
- Add four default web syntax checks for dynamic code, HTML assignments,
  credential literals and legacy digests. Opt into route middleware checks
  with `project.required_route_guard` in version 2.
- Run `alchemi arena run` offline to measure the built-in web rules on five
  embedded files. The default CLI test suite checks the exact labels.
- Run `--run-analyzer apple` with `scan` or `audit` for ten local checks across
  Swift syntax, app property lists, entitlements and privacy manifests.
- Import SwiftLint JSON or run three SwiftLint rules in an isolated container.
  Check SwiftURL package reports against local SwiftPM pins, including clean records.
- Preview or create a strict project configuration with `alchemi init`. Select
  `scan --report-version 2` for platform hints in JSON and SARIF.
- Run selected Semgrep, Gitleaks and OSV-Scanner checks locally in isolated
  containers with `scan` or `audit`. Offline report imports remain available.
- Review working changes and pinned Git commits, trace impacted modules and
  tests, and compare behavior in isolated Node, Python and browser runs.
- Scan web sources locally and export JSON or SARIF. Import existing reports
  without launching external scanners.
- Check acceptance examples, challenge passing tests and verify candidate
  repairs in memory. Use the optional stdio MCP adapter for agent workflows.
- Preview a GitHub PR summary locally or explicitly publish from a trusted job.

The candidate archive contains the native CLI and license files. Install
adapters and sandbox images separately. No public binary has been approved
by this release plan.
