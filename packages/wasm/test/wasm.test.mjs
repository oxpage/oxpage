import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { createOxDoc } from "../dist/index.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const wasmPath = path.resolve(__dirname, "../pkg/oxdoc_wasm_bg.wasm");

test("@oxdoc/wasm loads WebAssembly binary and renders CSV to SVG, PNG, viewport, and PDF", async () => {
  const wasmBytes = await readFile(wasmPath);
  const engine = await createOxDoc({ wasm: wasmBytes });

  try {
    assert.equal(engine.fontFaceCount, 0);

    const csv = new TextEncoder().encode(
      "Department,Q1,Q2,Q3,Total\nEngineering,420000,460000,510000,1390000\nProduct,280000,310000,340000,930000\n",
    );
    const doc = await engine.open("quarterly-budget.csv", csv);

    try {
      assert.equal(doc.kind, "xlsx");
      assert.ok(doc.pageCount >= 1);
      assert.equal(doc.sheetNames.length, 1);

      const svg = doc.renderPageSvg(0);
      assert.ok(svg.includes("<svg"), "expected SVG output");
      assert.ok(svg.includes("Engineering"), "expected cell text in SVG");

      const viewportSvg = doc.renderSheetViewportSvg(0, {
        scrollX: 0,
        scrollY: 0,
        widthPt: 640,
        heightPt: 360,
      });
      assert.ok(viewportSvg.includes("<svg"), "expected viewport SVG output");

      const png = doc.renderPagePng(0, 96);
      assert.equal(png[0], 0x89);
      assert.equal(png[1], 0x50);
      assert.equal(png[2], 0x4e);
      assert.equal(png[3], 0x47);

      const pdf = doc.exportPdf();
      const header = new TextDecoder().decode(pdf.slice(0, 8));
      assert.equal(header, "%PDF-1.7");
    } finally {
      doc.dispose();
    }
  } finally {
    engine.dispose();
  }
});
