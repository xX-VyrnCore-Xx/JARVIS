import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [
    react(),
    // The page carries a strict content security policy for the release; the dev server injects inline
    // styles for hot reload, so the policy is left out of the dev server only (index.html and the
    // desktop shell keep it, and the tests check both).
    { name: "dev-without-csp", apply: "serve", transformIndexHtml: (html: string) => html.replace(/<meta http-equiv="Content-Security-Policy"[^>]*>/, "") },
  ],
  // The 3D avatar is its own chunk, loaded only when the window has a GPU.
  build: { chunkSizeWarningLimit: 1000 },
  test: { environment: "jsdom", globals: false, include: ["src/**/*.test.{ts,tsx}"], setupFiles: ["src/test-setup.ts"], testTimeout: 20000 },
});
