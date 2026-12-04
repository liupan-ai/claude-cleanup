import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

// Tauri 开发约定：固定端口 1420，HMR 走 1421
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "127.0.0.1",
    hmr: {
      protocol: "ws",
      host: "127.0.0.1",
      port: 1421,
    },
  },
  build: {
    target: "es2021",
    minify: "esbuild",
  },
});
