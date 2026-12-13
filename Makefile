# Git hooks may run without the interactive shell's rustup environment.
CARGO ?= $(shell command -v cargo || printf '%s' "$$HOME/.cargo/bin/cargo")

.PHONY: check build
check:
	"$(CARGO)" fmt --all --check
	"$(CARGO)" clippy --locked --workspace --all-targets -- -D warnings
	"$(CARGO)" test --locked --workspace

build:
	"$(CARGO)" build --locked --release --workspace

.PHONY: check-typescript
check-typescript:
	@test -n "$$TYPESCRIPT" || { echo "Set TYPESCRIPT to the absolute path of lib/typescript.js"; exit 2; }
	"$(CARGO)" test --locked -p alchemi-cli --test typescript -- --ignored
