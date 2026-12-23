# brd web UI

Leptos (client-side rendered), built to wasm with [trunk](https://trunkrs.dev). `make web` writes
`web/dist`, which release builds embed into the `brd` binary.

Needs `brew install rustup trunk`; `rust-toolchain.toml` adds the wasm target on first use.

```sh
make dev-web                      # rebuilds web/dist on change
cargo run -- serve --port 7778    # a debug build serves web/dist from disk: reload to see it
make check                        # tests, clippy, rustfmt
```

Set `BRD_DB` to a copy while developing: the server writes to Jira for real. `--offline` reads and sends nothing, and a debug build
sends Jira's traffic to `BRD_JIRA_URL` when that is a `http://127.0.0.1:…` stand-in.
