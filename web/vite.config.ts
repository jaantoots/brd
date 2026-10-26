import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

export default defineConfig({
  plugins: [solid()],
  server: {
    port: 5173,
    proxy: {
      "/api": {
        target: process.env.BRD_API ?? "http://127.0.0.1:7777",
      },
    },
  },
  build: { outDir: "dist", emptyOutDir: true, target: "es2022" },
});
