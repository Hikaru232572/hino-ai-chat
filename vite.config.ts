/// <reference types="vitest/config" />

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { configDefaults } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: [
        "**/src-tauri/**",
        "**/.local/**",
        "**/.oil-ui/**",
        "**/.git/**",
        "**/research/**",
        "**/artifacts/**",
        "**/resources/**",
        "**/dist/**",
        "**/*.exe",
        "**/*.dll",
        "**/*.sqlite*",
      ],
    },
  },
  test: {
    exclude: [...configDefaults.exclude, "research/**"],
  },
  clearScreen: false,
  build: { target: "es2022" },
});
