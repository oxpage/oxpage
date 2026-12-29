import { createReadStream, existsSync, statSync } from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "../..");
const port = Number(process.env.PORT ?? 4173);

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json; charset=utf-8",
};

const server = http.createServer((req, res) => {
  const urlPath = (req.url ?? "/").split("?")[0];
  const rel = urlPath === "/" ? "/examples/browser-viewer/index.html" : urlPath;
  const candidate = urlPath.startsWith("/packages/")
    ? path.resolve(repoRoot, "." + rel)
    : path.resolve(__dirname, "." + (urlPath === "/" ? "/index.html" : urlPath));

  if (!candidate.startsWith(repoRoot) || !existsSync(candidate) || statSync(candidate).isDirectory()) {
    res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
    res.end("Not found");
    return;
  }

  const ext = path.extname(candidate).toLowerCase();
  res.writeHead(200, {
    "Content-Type": MIME[ext] ?? "application/octet-stream",
    "Cache-Control": "no-cache",
  });
  createReadStream(candidate).pipe(res);
});

server.listen(port, "127.0.0.1", () => {
  console.log(`oxdoc browser viewer running at http://127.0.0.1:${port}`);
});
