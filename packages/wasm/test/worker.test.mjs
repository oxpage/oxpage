import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createFontShardLoader, createOxPageWorker } from "../dist/index.js";
import { attachOxPageWorker } from "../dist/worker-entry.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const wasmPath = path.resolve(__dirname, "../pkg/oxpage_wasm_bg.wasm");
const samplesDir = path.resolve(__dirname, "../../../examples/samples");
const fontPath = path.resolve(__dirname, "../../../assets/fonts/DejaVuSans.ttf");
const cjkShardPath = path.resolve(__dirname, "../../../assets/fonts/DroidSansCJK-Common.ttf");

test("OxPageWorker runs off-thread RPC for font loading, SVG/PNG rendering, and subsetted PDF export", async () => {
  const channel = new MessageChannel();
  const detach = attachOxPageWorker(channel.port2);
  const wasmBytes = await readFile(wasmPath);
  const fontBytes = await readFile(fontPath);

  const worker = await createOxPageWorker({
    worker: channel.port1,
    wasm: wasmBytes,
    fonts: [fontBytes],
  });

  try {
    assert.ok(worker.fontFaceCount >= 1, "expected preloaded font inside worker");

    const docxBytes = await readFile(path.join(samplesDir, "oxpage-whitepaper-en.docx"));
    const doc = await worker.open("oxpage-whitepaper-en.docx", docxBytes);
    try {
      assert.equal(doc.kind, "docx");
      assert.ok(doc.pageCount >= 2);

      const svg = await doc.renderPageSvg(0);
      assert.ok(svg.includes("<svg"));
      assert.ok(svg.length > 2000, `expected rich vector SVG, got ${svg.length} bytes`);

      const png = await doc.renderPagePng(0, 96);
      assert.deepEqual(Array.from(png.slice(0, 4)), [0x89, 0x50, 0x4e, 0x47]);

      const pdf = await doc.exportPdf();
      assert.equal(new TextDecoder().decode(pdf.slice(0, 8)), "%PDF-1.7");
    } finally {
      await doc.dispose();
    }

    // Verify TrueType font subsetting on a pure-text/table CSV with 757 KB DejaVuSans.ttf loaded
    const csvBytes = await readFile(path.join(samplesDir, "revenue-summary.csv"));
    const csvDoc = await worker.open("revenue-summary.csv", csvBytes);
    try {
      const vpSvg = await csvDoc.renderSheetViewportSvg(0, { widthPt: 640, heightPt: 360 });
      assert.ok(vpSvg.includes("<svg"));
      const csvPdf = await csvDoc.exportPdf();
      assert.equal(new TextDecoder().decode(csvPdf.slice(0, 8)), "%PDF-1.7");
      assert.ok(
        csvPdf.byteLength < 40_000,
        `expected subsetted TrueType PDF < 40 KB (full DejaVuSans.ttf is 757 KB), got ${csvPdf.byteLength} bytes`,
      );
    } finally {
      await csvDoc.dispose();
    }
  } finally {
    await worker.dispose();
    detach();
    channel.port2.close();
  }
});

test("FontShardLoader lazily loads compact CJK font shard only when CJK text appears", async () => {
  const channel = new MessageChannel();
  const detach = attachOxPageWorker(channel.port2);
  const wasmBytes = await readFile(wasmPath);
  const latinBytes = await readFile(fontPath);
  const cjkBytes = await readFile(cjkShardPath);

  const worker = await createOxPageWorker({
    worker: channel.port1,
    wasm: wasmBytes,
  });

  try {
    const loader = createFontShardLoader(worker, [
      { id: "latin", source: latinBytes, stage: "core" },
      {
        id: "cjk-common",
        source: cjkBytes,
        stage: "cjk",
        unicodeRanges: [[0x4e00, 0x9fff]],
      },
    ]);

    await loader.ensureStage("core");
    assert.deepEqual(loader.loadedShardIds, ["latin"]);

    // ASCII text should NOT trigger CJK shard load
    await loader.ensureForText("Hello oxpage 2027");
    assert.equal(loader.isLoaded("cjk-common"), false);

    // Chinese text triggers on-demand CJK shard load into the worker
    const total = await loader.ensureForText("纯 Rust 文档排版引擎");
    assert.equal(loader.isLoaded("cjk-common"), true);
    assert.ok(total >= 2);
  } finally {
    await worker.dispose();
    detach();
    channel.port2.close();
  }
});
