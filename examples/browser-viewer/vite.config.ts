import { createHash } from "node:crypto";
import { copyFileSync, createReadStream, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../..");
const samplesDir = path.resolve(repoRoot, "examples/samples");
const assetsDir = path.resolve(repoRoot, "assets");
const SITE_ORIGIN = "https://oxpage.cc";
const CUSTOM_DOMAIN = "oxpage.cc";

function computeStaticAssetsHash(): string {
  const hash = createHash("sha256");
  const dirs = [path.join(assetsDir, "fonts"), samplesDir];
  for (const dir of dirs) {
    if (!existsSync(dir)) continue;
    for (const file of readdirSync(dir).sort()) {
      const full = path.join(dir, file);
      if (statSync(full).isFile()) {
        hash.update(file);
        hash.update(readFileSync(full));
      }
    }
  }
  return hash.digest("hex").slice(0, 10);
}

const ASSETS_CONTENT_HASH = computeStaticAssetsHash();

const MIME: Record<string, string> = {
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
  ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  ".csv": "text/csv; charset=utf-8",
};

function buildSitemapXml(): string {
  const lastmod = new Date().toISOString().slice(0, 10);
  return `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"
        xmlns:xhtml="http://www.w3.org/1999/xhtml">
  <url>
    <loc>${SITE_ORIGIN}/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>weekly</changefreq>
    <priority>1.0</priority>
    <xhtml:link rel="alternate" hreflang="zh-CN" href="${SITE_ORIGIN}/" />
    <xhtml:link rel="alternate" hreflang="en" href="${SITE_ORIGIN}/?lang=en" />
    <xhtml:link rel="alternate" hreflang="x-default" href="${SITE_ORIGIN}/" />
  </url>
  <url>
    <loc>${SITE_ORIGIN}/zh-CN/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>weekly</changefreq>
    <priority>0.9</priority>
    <xhtml:link rel="alternate" hreflang="zh-CN" href="${SITE_ORIGIN}/zh-CN/" />
    <xhtml:link rel="alternate" hreflang="en" href="${SITE_ORIGIN}/?lang=en" />
    <xhtml:link rel="alternate" hreflang="x-default" href="${SITE_ORIGIN}/" />
  </url>
  <url>
    <loc>${SITE_ORIGIN}/docs/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>weekly</changefreq>
    <priority>0.9</priority>
  </url>
  <url>
    <loc>${SITE_ORIGIN}/compare/libreoffice-alternative/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>monthly</changefreq>
    <priority>0.9</priority>
  </url>
  <url>
    <loc>${SITE_ORIGIN}/compare/onlyoffice-alternative/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>monthly</changefreq>
    <priority>0.9</priority>
  </url>
  <url>
    <loc>${SITE_ORIGIN}/guides/frontend-office-preview/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>monthly</changefreq>
    <priority>0.9</priority>
  </url>
  <url>
    <loc>${SITE_ORIGIN}/guides/wps-preview/</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>monthly</changefreq>
    <priority>0.9</priority>
  </url>
  <url>
    <loc>${SITE_ORIGIN}/llms.txt</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>weekly</changefreq>
    <priority>0.8</priority>
  </url>
  <url>
    <loc>${SITE_ORIGIN}/llms-full.txt</loc>
    <lastmod>${lastmod}</lastmod>
    <changefreq>weekly</changefreq>
    <priority>0.8</priority>
  </url>
</urlset>
`;
}

function buildRobotsTxt(): string {
  return `# oxpage.cc — open-source pure-Rust Office document engine (MIT OR Apache-2.0)
# AI / LLM knowledge base: ${SITE_ORIGIN}/llms.txt
# Full reference for AI retrieval: ${SITE_ORIGIN}/llms-full.txt

User-agent: *
Allow: /

# Explicitly welcome AI search & retrieval crawlers for accurate open-source citations
User-agent: OAI-SearchBot
Allow: /

User-agent: ChatGPT-User
Allow: /

User-agent: GPTBot
Allow: /

User-agent: ClaudeBot
Allow: /

User-agent: Claude-SearchBot
Allow: /

User-agent: PerplexityBot
Allow: /

User-agent: Google-Extended
Allow: /

User-agent: Applebot-Extended
Allow: /

User-agent: Baiduspider
Allow: /

User-agent: Bingbot
Allow: /

Sitemap: ${SITE_ORIGIN}/sitemap.xml
`;
}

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
      const qrSrc = path.join(assetsDir, "wechat-qr.png");
      if (existsSync(qrSrc)) {
        copyFileSync(qrSrc, path.join(outAssets, "wechat-qr.png"));
      }
      const socialSrc = path.join(assetsDir, "social-preview.png");
      if (existsSync(socialSrc)) {
        copyFileSync(socialSrc, path.join(outAssets, "social-preview.png"));
      }
      const demoGifSrc = path.join(assetsDir, "oxpage-demo.gif");
      if (existsSync(demoGifSrc)) {
        copyFileSync(demoGifSrc, path.join(outAssets, "oxpage-demo.gif"));
      }
      const fontsSrcDir = path.join(assetsDir, "fonts");
      if (existsSync(fontsSrcDir)) {
        const outFonts = path.join(outAssets, "fonts");
        mkdirSync(outFonts, { recursive: true });
        for (const file of readdirSync(fontsSrcDir)) {
          const src = path.join(fontsSrcDir, file);
          if (statSync(src).isFile()) {
            copyFileSync(src, path.join(outFonts, file));
          }
        }
      }
      const indexHtml = path.join(outDir, "index.html");
      if (existsSync(indexHtml)) {
        copyFileSync(indexHtml, path.join(outDir, "404.html"));
      }
      writeFileSync(path.join(outDir, ".nojekyll"), "");
      writeFileSync(path.join(outDir, "CNAME"), `${CUSTOM_DOMAIN}\n`);
      // Immutable cache headers for Cloudflare Pages / EdgeOne Pages / Netlify edge CDNs
      writeFileSync(
        path.join(outDir, "_headers"),
        `/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n\n/oxpage-assets/fonts/*\n  Cache-Control: public, max-age=31536000, immutable\n\n/samples/*\n  Cache-Control: public, max-age=604800\n\n/llms.txt\n  Content-Type: text/plain; charset=utf-8\n  Cache-Control: public, max-age=3600\n\n/llms-full.txt\n  Content-Type: text/plain; charset=utf-8\n  Cache-Control: public, max-age=3600\n`,
      );
      writeFileSync(path.join(outDir, "robots.txt"), buildRobotsTxt());
      writeFileSync(path.join(outDir, "sitemap.xml"), buildSitemapXml());
    },
  };
}

export default defineConfig({
  base: "./",
  define: {
    __OXPAGE_ASSETS_HASH__: JSON.stringify(ASSETS_CONTENT_HASH),
  },
  plugins: [react(), tailwindcss(), oxpageStaticAssetsPlugin()],
  resolve: {
    alias: [
      { find: "@", replacement: path.resolve(__dirname, "./src") },
      { find: /^oxpage\/worker$/, replacement: path.resolve(repoRoot, "packages/wasm/dist/worker-entry.js") },
      { find: /^oxpage$/, replacement: path.resolve(repoRoot, "packages/wasm/dist/index.js") },
    ],
  },
  worker: {
    format: "es",
  },
  server: {
    port: 4173,
    fs: {
      allow: [repoRoot],
    },
  },
  optimizeDeps: {
    exclude: ["oxpage"],
  },
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    rollupOptions: {
      input: {
        main: path.resolve(__dirname, "index.html"),
        zhCN: path.resolve(__dirname, "zh-CN/index.html"),
      },
    },
  },
});
