.PHONY: web build install dev test check

web:
	npm --prefix web ci
	npm --prefix web run build

build: web
	cargo build --release
	@echo "binary: target/release/brd"

# Builds the web UI first: the release binary embeds web/dist at compile time.
install: web
	cargo install --path . --locked

dev:
	@echo "Run in two terminals:"
	@echo "  cargo run -- serve          # API on http://127.0.0.1:7777"
	@echo "  npm --prefix web run dev    # Vite dev server, proxies /api to :7777"

test:
	cargo test
	cargo clippy --all-targets -- -D warnings

check: test
	cargo fmt --check
