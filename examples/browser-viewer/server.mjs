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
  ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
  ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  ".csv": "text/csv; charset=utf-8",
};

const server = http.createServer((req, res) => {
  const urlPath = (req.url ?? "/").split("?")[0];
  let candidate;
  if (urlPath.startsWith("/wasm/")) {
    candidate = path.resolve(repoRoot, "packages/wasm", urlPath.slice("/wasm/".length));
  } else if (urlPath.startsWith("/samples/")) {
    candidate = path.resolve(repoRoot, "examples/samples", urlPath.slice("/samples/".length));
  } else {
    candidate = path.resolve(__dirname, "." + (urlPath === "/" ? "/index.html" : urlPath));
  }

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
  console.log(`oxdoc Playground running at http://127.0.0.1:${port}`);
});
