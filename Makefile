# Git hooks may run without the interactive shell's rustup environment.
CARGO ?= $(shell command -v cargo || printf '%s' "$$HOME/.cargo/bin/cargo")

.PHONY: check build
check:
	sh tools/test_pre_push.sh
	python3 -IB tools/test_scanner_evidence.py
	python3 -IB tools/test_release_statement.py
	"$(CARGO)" fmt --all --check
	"$(CARGO)" clippy --locked --workspace --all-targets -- -D warnings
	"$(CARGO)" test --locked --workspace

build:
	"$(CARGO)" build --locked --release --workspace

.PHONY: check-typescript
check-typescript:
	@test -n "$$TYPESCRIPT" || { echo "Set TYPESCRIPT to the absolute path of lib/typescript.js"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --test typescript -- --ignored

.PHONY: build-mcp check-mcp
build-mcp: build
	npm --prefix packages/alchemi-mcp run build

check-mcp: build
	npm --prefix packages/alchemi-mcp test

.PHONY: check-sandbox
check-sandbox: build-mcp
	node --test packages/alchemi-mcp/test/sandbox.mjs

.PHONY: check-command-tests
check-command-tests:
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_PYTHON_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Node and Python image IDs and local Docker socket"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --test command_test -- --include-ignored --test-threads=1

.PHONY: check-rust-tests
check-rust-tests:
	python3 -IB crates/alchemi-sandbox/tests/rust_guest.py
	@test -n "$$ALCHEMI_RUST_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Rust image ID and local Docker socket"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --test rust_test -- --include-ignored --test-threads=1

.PHONY: check-rust-comparison
check-rust-comparison: build
	node --test tools/rust-compare.test.mjs

.PHONY: check-audit
check-audit:
	"$(CARGO)" test --locked -p alchemi-cli --test audit -- --ignored

.PHONY: check-render
check-render:
	@test -n "$$ALCHEMI_PYTHON_IMAGE" && test -n "$$ALCHEMI_BROWSER_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Python and browser image IDs and local Docker socket"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --test render -- --include-ignored --test-threads=1

.PHONY: check-render-mcp
check-render-mcp: build-mcp
	@test -n "$$ALCHEMI_PYTHON_IMAGE" && test -n "$$ALCHEMI_BROWSER_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Python and browser image IDs and local Docker socket"; exit 2; }
	node --test packages/alchemi-mcp/test/page-fix.mjs

.PHONY: check-browser
check-browser: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test browser -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/browser.mjs

.PHONY: check-fix
check-fix: build
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Node image ID and local Docker socket"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --test fix
	node --test tools/github-fix.test.mjs

.PHONY: check-repair
check-repair: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test repair -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/repair.mjs

.PHONY: check-challenge
check-challenge: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test challenge -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/challenge.mjs

.PHONY: check-python
check-python: build-mcp
	python3 -IB crates/alchemi-sandbox/tests/test_memory_guest.py
	"$(CARGO)" test --locked -p alchemi-cli --test python -- --ignored --test-threads=1
	"$(CARGO)" test --locked -p alchemi-cli --test run_tests --test test_inputs --test test_input_review --test test_challenge -- --include-ignored --test-threads=1
	node --test packages/alchemi-mcp/test/python.mjs

.PHONY: check-image-tools
check-image-tools: build-mcp
	@test -n "$(ALCHEMI_TOOL_IMAGE)" || { echo "Set ALCHEMI_TOOL_IMAGE to the trusted launcher image ID"; exit 2; }
	node --test packages/alchemi-mcp/test/image-tools.mjs

.PHONY: check-pytest-asyncio
check-pytest-asyncio:
	"$(CARGO)" test --locked -p alchemi-cli --test pytest_asyncio -- --include-ignored

.PHONY: check-scaling
check-scaling: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test scaling -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/scaling.mjs

.PHONY: check-transitions
check-transitions: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test transitions -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/transitions.mjs

.PHONY: check-persistence
check-persistence: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test persistence -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/persistence.mjs

.PHONY: check-locators
check-locators: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test locators -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/locators.mjs

.PHONY: check-scenarios
check-scenarios: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test scenarios -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/scenarios.mjs

.PHONY: check-checklist
check-checklist: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test checklist -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/checklist.mjs

.PHONY: check-api
check-api: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test api -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/api.mjs

.PHONY: check-examples
check-examples: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test examples -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/examples.mjs

.PHONY: check-strengthen
check-strengthen: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test strengthen -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/strengthen.mjs

.PHONY: check-compare
check-compare: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test compare -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/compare.mjs

.PHONY: check-explore
check-explore: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test explore -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/explore.mjs

.PHONY: check-tables
check-tables: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test tables -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/tables.mjs

.PHONY: check-node-tests
check-node-tests: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test node_tests -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/node-tests.mjs

.PHONY: check-review-challenge
check-review-challenge: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test review_challenge -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/review-challenge.mjs

.PHONY: check-inputs
check-inputs: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test inputs -- --include-ignored --test-threads=1
	node --test packages/alchemi-mcp/test/inputs.mjs

.PHONY: check-invariants
check-invariants: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test invariants -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/invariants.mjs

.PHONY: check-rejections
check-rejections: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test rejections -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/rejections.mjs

.PHONY: check-dependencies
check-dependencies: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test dependencies -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/dependencies.mjs

.PHONY: check-openapi
check-openapi: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test openapi -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/openapi.mjs

.PHONY: check-schemas
check-schemas: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test schemas -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/schemas.mjs

.PHONY: check-http-compare
check-http-compare: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test http_compare -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/http-compare.mjs

.PHONY: check-suggestions
check-suggestions: build-mcp
	"$(CARGO)" test --locked -p alchemi-cli --test suggestions -- --ignored --test-threads=1
	node --test packages/alchemi-mcp/test/suggestions.mjs

.PHONY: check-quarantine
check-quarantine:
	"$(CARGO)" test --locked -p alchemi-core quarantine
	"$(CARGO)" test --locked -p alchemi-cli --test quarantine -- --include-ignored --test-threads=1

.PHONY: check-triage
check-triage: build-mcp
	"$(CARGO)" test --locked -p alchemi-core triage
	"$(CARGO)" test --locked -p alchemi-cli --test triage -- --include-ignored --test-threads=1
	node --test packages/alchemi-mcp/test/triage.mjs

.PHONY: check-bisect
check-bisect: build-mcp
	"$(CARGO)" test --locked -p alchemi-core bisect
	"$(CARGO)" test --locked -p alchemi-cli --test bisect -- --include-ignored --test-threads=1
	node --test packages/alchemi-mcp/test/bisect.mjs

.PHONY: check-review
check-review: build-mcp
	python3 -IB tools/test_benchmark_review.py
	"$(CARGO)" test --locked -p alchemi-cli --test review -- --include-ignored --test-threads=1
	node --test packages/alchemi-mcp/test/review.mjs

.PHONY: check-gate
check-gate: build
	python3 -IB tools/test_benchmark_gate.py
	"$(CARGO)" test --locked -p alchemi-cli --test gate --test plan --test serve

.PHONY: check-github-review
check-github-review: build
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Node image ID and local Docker socket"; exit 2; }
	node --test tools/github-review.test.mjs

.PHONY: check-package
check-package:
	python3 -IB tools/test_package_cli.py
	python3 -IB tools/test_vm_template.py
	PATH="$(dir $(CARGO)):$$PATH" python3 tools/package_cli.py

.PHONY: check-analyzers
check-analyzers:
	"$(CARGO)" test --locked -p alchemi-cli --test analyzers -- --include-ignored --test-threads=1

.PHONY: check-swift
check-swift:
	"$(CARGO)" test --locked -p alchemi-cli --test swift -- --include-ignored --test-threads=1

.PHONY: check-apple
check-apple:
	"$(CARGO)" test --locked -p alchemi-cli --test apple -- --include-ignored --test-threads=1

.PHONY: check-index
check-index:
	"$(CARGO)" test --locked --release -p alchemi-cli --test index -- --ignored --nocapture

.PHONY: check-backend check-macos-vm
check-backend: build-mcp
	@test -n "$$ALCHEMI_TEST_BACKEND" || { echo "Choose ALCHEMI_TEST_BACKEND"; exit 2; }
	node --test --test-name-pattern='selected backend proves' packages/alchemi-mcp/test/sandbox.mjs

check-macos-vm:
	./tools/macos-vm/check.sh

# Set ALCHEMI_ENCLOSURE_ENGINE=container for real machines on Apple silicon.
.PHONY: check-enclosure
check-enclosure:
	@test -n "$$ALCHEMI_ENCLOSURE_IMAGE" || { echo "Set an image from tools/enclosure.Dockerfile, and the static Linux binary unless the image holds one"; exit 2; }
	npm --prefix packages/alchemi-mcp run build
	node --test tools/enclosure.test.mjs

.PHONY: check-swift-build
check-swift-build:
	@test -n "$$ALCHEMI_MACOS_BUNDLE" && test -n "$$ALCHEMI_MACOS_IMAGE" || { echo "Set ALCHEMI_MACOS_BUNDLE and ALCHEMI_MACOS_IMAGE"; exit 2; }
	"$(CARGO)" test --locked --release -p alchemi-cli --test swift_build -- --include-ignored --test-threads=1

.PHONY: check-forge-fix check-forgejo-fix-live
check-forge-fix: build
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Node image ID and local Docker socket"; exit 2; }
	ALCHEMI_CONTROLLED_FIX_TEST=0 node --test tools/forge-fix.test.mjs

check-forgejo-fix-live: build
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" && test -n "$$ALCHEMI_FORGEJO_IMAGE" || { echo "Set the Node and Forgejo image IDs and local Docker socket"; exit 2; }
	ALCHEMI_FORGE_FIX_LIVE=1 node --test tools/forgejo-live.test.mjs

.PHONY: check-forge-review check-forge-runtime check-forgejo-live
check-forge-review: build
	node --test tools/forge-review.test.mjs tools/forgejo-poll.test.mjs

check-forge-runtime: build
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Node image ID and local Docker socket"; exit 2; }
	ALCHEMI_FORGE_RUNTIME=1 node --test tools/forge-review.test.mjs

check-forgejo-live: build
	@test -n "$$ALCHEMI_FORGEJO_IMAGE" || { echo "Set the local rootless Forgejo image ID"; exit 2; }
	node --test tools/forgejo-live.test.mjs

.PHONY: check-agent-flow check-ci
check-agent-flow: build
	node --test tools/alchemi-flow.test.mjs

check-ci: check-forge-review check-agent-flow
	ALCHEMI_CONTROLLED_FIX_TEST=1 node --test tools/forge-fix.test.mjs
	node --test packages/alchemi-action/run.test.mjs

.PHONY: check-xcode-test
check-xcode-test:
	@test -n "$$ALCHEMI_MACOS_BUNDLE" && test -n "$$ALCHEMI_MACOS_IMAGE" || { echo "Set ALCHEMI_MACOS_BUNDLE and ALCHEMI_MACOS_IMAGE"; exit 2; }
	"$(CARGO)" test --locked --release -p alchemi-cli --test xcode_test -- --include-ignored --test-threads=1

.PHONY: check-app-store
check-app-store:
	"$(CARGO)" test --locked -p alchemi-cli --test app_store -- --include-ignored

.PHONY: check-ios-journeys
check-ios-journeys:
	@test "$$(uname -s)-$$(uname -m)" = Darwin-arm64 || { echo "Requires Apple silicon with Xcode and XcodeGen"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --bin alchemi synthetic_ios_journeys -- --ignored --nocapture

.PHONY: check-github-org check-github-org-runtime
check-github-org: build
	node --test tools/github-org.test.mjs tools/autopilot.test.mjs tools/image-backup.test.mjs

check-github-org-runtime: build-mcp
	@test -n "$$ALCHEMI_SANDBOX_IMAGE" && test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the Node image ID and local Docker socket"; exit 2; }
	ALCHEMI_ORG_RUNTIME=1 node --test tools/github-org.test.mjs tools/autopilot.test.mjs

.PHONY: check-image-backup
check-image-backup:
	@test -n "$$ALCHEMI_DOCKER_SOCKET" || { echo "Set the local Docker socket"; exit 2; }
	ALCHEMI_BACKUP_RUNTIME=1 node --test tools/image-backup.test.mjs

.PHONY: check-arena
check-arena: build
	node --test tools/arena.test.mjs tools/arena-pulls.test.mjs
	node tools/arena.mjs
	node site/check.mjs
