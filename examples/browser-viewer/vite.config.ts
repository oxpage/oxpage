import { copyFileSync, createReadStream, existsSync, mkdirSync, readdirSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../..");
const samplesDir = path.resolve(repoRoot, "examples/samples");
const assetsDir = path.resolve(repoRoot, "assets");

const MIME: Record<string, string> = {
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  ".csv": "text/csv; charset=utf-8",
};

function oxpageStaticAssetsPlugin(): Plugin {
  return {
    name: "oxpage-static-assets",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const urlPath = (req.url ?? "/").split("?")[0];
        let target: string | null = null;
        if (urlPath.startsWith("/samples/")) {
          target = path.resolve(samplesDir, urlPath.slice("/samples/".length));
        } else if (urlPath.startsWith("/oxpage-assets/")) {
          target = path.resolve(assetsDir, urlPath.slice("/oxpage-assets/".length));
        }
        if (
          target &&
          (target.startsWith(samplesDir) || target.startsWith(assetsDir)) &&
          existsSync(target) &&
          !statSync(target).isDirectory()
        ) {
          const ext = path.extname(target).toLowerCase();
          res.setHeader("Content-Type", MIME[ext] ?? "application/octet-stream");
          res.setHeader("Cache-Control", "no-cache");
          createReadStream(target).pipe(res);
          return;
        }
        next();
      });
    },
    closeBundle() {
      const outDir = path.resolve(__dirname, "dist");
      const outSamples = path.join(outDir, "samples");
      const outAssets = path.join(outDir, "oxpage-assets");
      mkdirSync(outSamples, { recursive: true });
      mkdirSync(outAssets, { recursive: true });

      for (const file of readdirSync(samplesDir)) {
        const src = path.join(samplesDir, file);
        if (statSync(src).isFile()) {
          copyFileSync(src, path.join(outSamples, file));
        }
      }
      for (const file of readdirSync(assetsDir)) {
        if (file.startsWith("preview-") && file.endsWith(".png")) {
          copyFileSync(path.join(assetsDir, file), path.join(outAssets, file));
        }
      }
      const logoSrc = path.join(assetsDir, "oxpage-logo.svg");
      if (existsSync(logoSrc)) {
        copyFileSync(logoSrc, path.join(outAssets, "oxpage-logo.svg"));
      }
      const indexHtml = path.join(outDir, "index.html");
      if (existsSync(indexHtml)) {
        copyFileSync(indexHtml, path.join(outDir, "404.html"));
      }
      writeFileSync(path.join(outDir, ".nojekyll"), "");
    },
  };
}

export default defineConfig({
  base: "./",
  plugins: [react(), tailwindcss(), oxpageStaticAssetsPlugin()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
      "@oxpage/wasm": path.resolve(repoRoot, "packages/wasm/dist/index.js"),
    },
  },
  server: {
    port: 4173,
    fs: {
      allow: [repoRoot],
    },
  },
  optimizeDeps: {
    exclude: ["@oxpage/wasm"],
  },
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
  },
});
