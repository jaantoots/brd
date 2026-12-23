.PHONY: web build install dev dev-web test check

# rust-toolchain.toml needs rustup's cargo; Homebrew keeps it off PATH. macOS make ignores
# this PATH when it runs simple commands without a shell, which a non-default SHELL prevents.
SHELL := /bin/bash
export PATH := $(shell brew --prefix rustup 2>/dev/null)/bin:$(PATH)

web:
	cd web && trunk build --release --cargo-profile wasm --locked

build: web
	cargo build --release
	@echo "binary: target/release/brd"

# Builds the web UI first: the release binary embeds web/dist at compile time.
install: web
	cargo install --path . --locked

dev:
	@echo "Run in two terminals:"
	@echo "  cargo run -- serve          # API on http://127.0.0.1:7777"
	@echo "  make dev-web                # trunk dev server on :5173, proxies /api to :7777"

# Its own dist, so a debug build never ends up embedded in the binary.
dev-web:
	mkdir -p target/web-dev
	cd web && trunk serve --dist ../target/web-dev --proxy-backend "$${BRD_API:-http://127.0.0.1:7777}/api"

test:
	cargo test --workspace
	cargo clippy --workspace --all-targets -- -D warnings

check: test
	cargo fmt --all --check
