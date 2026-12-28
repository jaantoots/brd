.PHONY: web build install restart dev dev-web test check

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
	@if launchctl print $(AGENT) >/dev/null 2>&1; then $(MAKE) restart; fi

# The server, where launchd runs it. It logs to ~/Library/Logs/brd.log.
AGENT = gui/$(shell id -u)/com.jaan.brd

restart:
	launchctl kickstart -k $(AGENT)

dev:
	@echo "Run in two terminals, against a copy of the database (BRD_DB):"
	@echo "  make dev-web                    # rebuilds web/dist on change"
	@echo "  cargo run -- serve --port 7778  # a debug build serves web/dist from disk"

dev-web:
	cd web && trunk watch

test:
	cargo test --workspace
	cargo clippy --workspace --all-targets -- -D warnings

check: test
	cargo fmt --all --check
