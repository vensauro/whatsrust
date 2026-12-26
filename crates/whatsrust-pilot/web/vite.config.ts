import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

// The pilot embeds dist/ in its binary (src/web.rs), so the file names are fixed.
export default defineConfig(({ mode }) => ({
  plugins: [svelte()],
  resolve: mode === "test" ? { conditions: ["browser"] } : undefined,
  build: {
    target: "es2022",
    cssCodeSplit: false,
    assetsInlineLimit: 0,
    modulePreload: false,
    rollupOptions: {
      output: { entryFileNames: "app.js", assetFileNames: "app[extname]" },
    },
  },
  server: {
    // `npm run dev` talks to a running pilot. changeOrigin: the pilot rejects a foreign Host header.
    proxy: { "/api": { target: process.env.PILOT_URL ?? "http://127.0.0.1:7280", changeOrigin: true } },
  },
  test: { environment: "jsdom", setupFiles: ["tests/setup.ts"], include: ["tests/**/*.test.ts"] },
}));
