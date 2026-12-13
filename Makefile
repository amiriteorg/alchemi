# Git hooks may run without the interactive shell's rustup environment.
export PATH := $(PATH):$(HOME)/.cargo/bin

.PHONY: check build
check:
	cargo fmt --all --check
	cargo clippy --locked --workspace --all-targets -- -D warnings
	cargo test --locked --workspace

build:
	cargo build --locked --release --workspace
