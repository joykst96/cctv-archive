import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { transform } from "lightningcss";
import { defineConfig, type Plugin } from "vite";
import { flattenColors } from "./scripts/flatten-colors.mjs";

const at = (path: string) => fileURLToPath(new URL(path, import.meta.url));
/** 지금까지 쓰던 화면이 요구하던 수준. TV 브라우저 때문에 올리지 않는다. */
const BROWSERS = { chrome: 85 << 16, safari: 14 << 16 };

/** 첫 화면이 그려지기 전에 테마를 정한다. 묶으면 늦게 돌아 화면이 번쩍인다. */
const themeScript: Plugin = {
  name: "theme-script",
  configureServer: (server) => void server.middlewares.use("/theme.js", (_, res) => {
    res.setHeader("Content-Type", "text/javascript");
    res.end(readFileSync(at("src/design-tokens/theme.js")));
  }),
  generateBundle() {
    this.emitFile({ type: "asset", fileName: "theme.js", source: readFileSync(at("src/design-tokens/theme.js"), "utf8") });
  },
};

const oldBrowserCss: Plugin = {
  name: "old-browser-css",
  enforce: "post",
  generateBundle(_, bundle) {
    for (const file of Object.values(bundle)) {
      if (file.type !== "asset" || !file.fileName.endsWith(".css")) continue;
      const code = Buffer.from(flattenColors(String(file.source)));
      file.source = transform({ filename: file.fileName, code, minify: true, targets: BROWSERS }).code;
    }
  },
};

export default defineConfig({
  plugins: [react(), themeScript, oldBrowserCss],
  build: {
    target: ["chrome85", "safari14"],
    cssMinify: false, // oldBrowserCss가 줄인다
    modulePreload: false,
    assetsInlineLimit: 0,
    chunkSizeWarningLimit: 1000,
    rolldownOptions: {
      input: { viewer: at("index.html"), login: at("login.html") },
      // 서버가 이름으로 바이너리에 박는다(server/src/http/assets.rs). 새 빌드인지는 ETag로 안다.
      output: { entryFileNames: "[name].js", chunkFileNames: "[name].js", assetFileNames: "[name][extname]" },
    },
  },
  server: {
    // 개발: `cargo run`으로 띄운 조회 서버에 물어본다. 로그인은 http://localhost:5173/login 에서.
    proxy: { "^/(login|login\\.css|logout|cameras\\.json|health|[^/@]+/\\d{8}/.*)$": "http://127.0.0.1:8081" },
  },
});
