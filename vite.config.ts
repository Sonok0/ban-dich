import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// Cấu hình theo khuyến nghị của Tauri: cổng cố định, không xóa màn hình console.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  // WebView2 (Windows) là Chromium, WKWebView (macOS) là WebKit/Safari.
  build: { target: ["es2022", "chrome120", "safari16"], chunkSizeWarningLimit: 1500 },
});
