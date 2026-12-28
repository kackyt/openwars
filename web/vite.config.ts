/// <reference types="vitest" />
import { vanillaExtractPlugin } from "@vanilla-extract/vite-plugin";
import react from "@vitejs/plugin-react-swc";
import { defineConfig } from "vite";

// https://vitejs.dev/config/
export default defineConfig({
  plugins: [react(), vanillaExtractPlugin()],
  server: {
    fs: {
      strict: false,
    },
  },
  test: {
    globals: true,
    environment: "jsdom",
    setupFiles: "./src/test/setup.ts",
    // @pixi/react は拡張子なしで react-reconciler を読み込み、Node では解決できないので Vite に任せる
    server: { deps: { inline: ["@pixi/react"] } },
  },
});
