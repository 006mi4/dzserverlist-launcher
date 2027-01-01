import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri erwartet einen festen Port und keine Bildschirm-Löschung.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  // Der Build-Ordner hat zehntausende Dateien. Überwacht Vite ihn, antwortet es
  // minutenlang nicht und sperrt Ordner, die build-msix.mjs löschen will.
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  build: { target: "es2022", outDir: "dist" },
});
