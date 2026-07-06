import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    // 開発時は Rust ソルバーAPI（:7878）へプロキシ。
    // localhost だと IPv6(::1) に解決されサーバ(127.0.0.1)へ届かない環境があるため IPv4 明示。
    proxy: { "/api": { target: "http://127.0.0.1:7878", changeOrigin: true } },
  },
  build: { outDir: "dist" },
});
