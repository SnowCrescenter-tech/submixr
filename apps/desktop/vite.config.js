import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

const rootDir = path.dirname(fileURLToPath(import.meta.url));

// Tauri 要求固定端口 + 不清屏，否则 Rust 侧连不上 dev server
export default defineConfig(({ command }) => {
  // 仅开发服务器或显式开启 UI 审计预览时允许打包 Mock IPC，生产发布包彻底裁剪假数据
  const enableMock = command === "serve" || process.env.VITE_ENABLE_MOCK === "true";

  return {
    plugins: [svelte(), tailwindcss()],
    clearScreen: false,
    define: {
      __SUBMIXR_ENABLE_MOCK__: JSON.stringify(enableMock),
    },
    resolve: {
      alias: {
        "#mock-ipc": path.resolve(
          rootDir,
          enableMock ? "src/lib/mock-ipc.ts" : "src/lib/mock-ipc.stub.ts",
        ),
      },
    },
    server: {
      port: 1420,
      strictPort: true,
      watch: { ignored: ["**/src-tauri/**"] },
    },
    build: {
      // 资源必须相对路径 + 固定文件名，Tauri 的 asset 协议按 path 直取
      target: "chrome105",
      minify: "esbuild",
      sourcemap: false,
      outDir: "dist",
      rollupOptions: {
        output: {
          entryFileNames: "assets/app.js",
          chunkFileNames: "assets/[name].js",
          assetFileNames: "assets/[name][extname]",
        },
      },
    },
  };
});
