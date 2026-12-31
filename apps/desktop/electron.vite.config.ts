import react from "@vitejs/plugin-react";
import { defineConfig } from "electron-vite";
import type { Plugin } from "vite";

const policy = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self' data:",
  "media-src 'self' blob: mediastream:",
  "connect-src wss: ws://127.0.0.1:* ws://localhost:*",
].join("; ");

/** Only in builds: development needs inline scripts for live reload. */
const contentSecurityPolicy: Plugin = {
  name: "content-security-policy",
  apply: "build",
  transformIndexHtml: () => [
    { tag: "meta", attrs: { "http-equiv": "Content-Security-Policy", content: policy } },
  ],
};

export default defineConfig({
  main: {},
  preload: {
    build: {
      // Sandboxed preload scripts must be CommonJS, each in one file.
      rollupOptions: {
        input: { index: "src/preload/index.ts", banner: "src/preload/banner.ts" },
        output: { format: "cjs", entryFileNames: "[name].cjs" },
      },
    },
  },
  renderer: {
    plugins: [react(), contentSecurityPolicy],
    build: {
      rollupOptions: {
        input: { index: "src/renderer/index.html", banner: "src/renderer/banner.html" },
      },
    },
  },
});
