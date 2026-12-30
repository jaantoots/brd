.PHONY: web build install agent restart dev dev-web test check

# rust-toolchain.toml needs rustup's cargo, which Homebrew keeps off PATH, behind its own if that is installed.
# macOS make looks up a simple command on the PATH it was started with, not this one, so cargo is called by its path.
export PATH := $(shell brew --prefix rustup 2>/dev/null)/bin:$(PATH)
CARGO := $(shell PATH="$(PATH)"; command -v cargo)

web:
	cd web && trunk build --release --cargo-profile wasm --locked

build: web
	$(CARGO) build --release
	@echo "binary: target/release/brd"

# Builds the web UI first: the release binary embeds web/dist at compile time.
install: web
	$(CARGO) install --path . --locked
	@if launchctl print $(AGENT) >/dev/null 2>&1; then $(MAKE) restart; fi

# The server, kept running by launchd (macOS). It logs to ~/Library/Logs/brd.log.
AGENT = gui/$(shell id -u)/com.jaan.brd
PLIST = $(HOME)/Library/LaunchAgents/com.jaan.brd.plist

# Booting out returns before the old one is gone, and until then the new one can't load.
agent:
	mkdir -p $(dir $(PLIST))
	sed 's|@HOME@|$(HOME)|g' com.jaan.brd.plist > $(PLIST)
	@launchctl bootout $(AGENT) 2>/dev/null; \
	for i in $$(seq 50); do launchctl print $(AGENT) >/dev/null 2>&1 || break; sleep 0.2; done
	launchctl bootstrap gui/$(shell id -u) $(PLIST)

restart:
	launchctl kickstart -k $(AGENT)

dev:
	@echo "Run in two terminals, against a copy of the database (BRD_DB):"
	@echo "  make dev-web                    # rebuilds web/dist on change"
	@echo "  cargo run -- serve --port 7778  # a debug build serves web/dist from disk"

dev-web:
	cd web && trunk watch

test:
	$(CARGO) test --workspace
	$(CARGO) clippy --workspace --all-targets -- -D warnings

check: test
	$(CARGO) fmt --all --check
