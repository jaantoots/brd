# brd web UI

Solid + TypeScript + Vite. The release build (`web/dist`) is embedded into the `brd` binary.

```sh
npm install
npm run dev        # Vite on :5173, proxies /api to brd serve on 127.0.0.1:7777 (override with BRD_API)
npm run build      # typecheck + build to dist/
npm run mock       # dev-only in-memory API mock + dist on :7788, for UI work without the Rust server
```
