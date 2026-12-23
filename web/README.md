# brd web UI

Leptos (client-side rendered), built to wasm with [trunk](https://trunkrs.dev). `make web` writes
`web/dist`, which release builds embed into the `brd` binary.

Needs `brew install rustup trunk`; `rust-toolchain.toml` adds the wasm target on first use.

```sh
cargo run -- serve   # API on http://127.0.0.1:7777
make dev-web         # trunk on :5173, proxies /api to :7777 (or $BRD_API)
make check           # tests, clippy, rustfmt
```
