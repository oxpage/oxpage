import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createOxPage } from "../dist/index.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const wasmPath = path.resolve(__dirname, "../pkg/oxpage_wasm_bg.wasm");
const samplesDir = path.resolve(__dirname, "../../../examples/samples");

const SAMPLE_CASES = [
  { file: "oxpage-whitepaper-en.docx", kind: "docx", minPages: 2, expectedText: "Pure-Rust" },
  { file: "oxpage-launch-deck-en.pptx", kind: "pptx", minPages: 4, expectedText: "oxpage" },
  { file: "oxpage-benchmark-en.xlsx", kind: "xlsx", minPages: 1, expectedText: "$3,573,000" },
  { file: "oxpage-whitepaper-zh.docx", kind: "docx", minPages: 2, expectedText: "AGPL" },
  { file: "oxpage-launch-deck-zh.pptx", kind: "pptx", minPages: 4, expectedText: "oxpage" },
  { file: "oxpage-benchmark-zh.xlsx", kind: "xlsx", minPages: 1, expectedText: "¥3,573,000" },
  { file: "revenue-summary.csv", kind: "xlsx", minPages: 1, expectedText: "Enterprise" },
];

test("@oxpage/wasm renders DOCX, PPTX, XLSX (with live formulas), and CSV to SVG, PNG, and PDF", async () => {
  const wasmBytes = await readFile(wasmPath);
  const engine = await createOxPage({ wasm: wasmBytes });

  try {
    assert.equal(engine.fontFaceCount, 0);

    for (const c of SAMPLE_CASES) {
      const bytes = await readFile(path.join(samplesDir, c.file));
      const doc = await engine.open(c.file, bytes);
      try {
        assert.equal(doc.kind, c.kind, `${c.file} kind mismatch`);
        assert.ok(doc.pageCount >= c.minPages, `${c.file} pageCount ${doc.pageCount} < ${c.minPages}`);

        const svg = doc.renderPageSvg(0);
        assert.ok(svg.includes("<svg"), `${c.file} missing <svg`);
        assert.ok(svg.includes(c.expectedText), `${c.file} SVG missing expected text "${c.expectedText}"`);

        if (c.kind === "xlsx") {
          assert.ok(doc.sheetNames.length >= 1);
          const vp = doc.renderSheetViewportSvg(0, { scrollX: 0, scrollY: 0, widthPt: 640, heightPt: 360 });
          assert.ok(vp.includes("<svg"), `${c.file} viewport missing <svg`);
        }

        const png = doc.renderPagePng(0, 96);
        assert.deepEqual(Array.from(png.slice(0, 4)), [0x89, 0x50, 0x4e, 0x47], `${c.file} invalid PNG magic`);

        const pdf = doc.exportPdf();
        assert.equal(new TextDecoder().decode(pdf.slice(0, 8)), "%PDF-1.7", `${c.file} invalid PDF header`);
      } finally {
        doc.dispose();
      }
    }
  } finally {
    engine.dispose();
  }
});
