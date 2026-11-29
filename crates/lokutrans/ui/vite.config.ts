// 画面 (WebView2) のビルド設定
//
// 成果物 (`dist/`) は build.rs が exe へ埋め込む。WebView2 (Chromium) だけを対象にする

import { defineConfig } from "vite";

export default defineConfig({
  clearScreen: false,
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "chrome120",
    // 埋め込むので、元のソースを晒す source map は出さない
    sourcemap: false,
  },
});
