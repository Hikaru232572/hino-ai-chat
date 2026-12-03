/// <reference types="vitest/config" />

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  test: { dir: "tests" },
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: [
        "**/src-tauri/**",
        "**/.local/**",
        "**/.oil-ui/**",
        "**/.git/**",
        "**/artifacts/**",
        "**/resources/**",
        "**/dist/**",
        "**/*.exe",
        "**/*.dll",
        "**/*.sqlite*",
      ],
    },
  },
  clearScreen: false,
  build: { target: "es2022" },
});
