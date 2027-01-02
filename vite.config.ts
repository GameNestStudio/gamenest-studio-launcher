/// <reference types="vitest/config" />
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [svelte()],
  // Only the TypeScript tests; scripts/*.test.mjs belong to node --test (test:release).
  test: {
    projects: [
      { extends: true, test: { name: "node", include: ["src/**/*.test.ts"], exclude: ["src/**/*.dom.test.ts"] } },
      // Mounted in a small DOM, for what only happens in the window: effects and clicks.
      {
        extends: true,
        resolve: { conditions: ["browser"] },
        test: { name: "dom", include: ["src/**/*.dom.test.ts"], environment: "happy-dom" },
      },
    ],
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "es2022",
    cssMinify: true,
    reportCompressedSize: false,
    // Two pages: the launcher and the small update window (src-tauri/src/self_update).
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("index.html", import.meta.url)),
        update: fileURLToPath(new URL("update.html", import.meta.url)),
      },
    },
  },
});
