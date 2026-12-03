import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    host: "127.0.0.1",
    port: 5183,
    strictPort: true,
    // 编辑器/工具写入时的临时目录会让 watcher 抛 EBUSY,直接忽略
    watch: { ignored: ["**/src-tauri/**", "**/*.tmpdir/**", "**/.*.tmpdir/**", "**/.logs/**"] },
  },
  build: { target: "chrome110", minify: "esbuild", sourcemap: false },
});
