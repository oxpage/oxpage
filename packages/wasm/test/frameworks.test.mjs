import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import React from "react";
import { effectScope, nextTick, ref } from "vue";
import { OxPageSessionController } from "../dist/index.js";
import * as ReactSdk from "../dist/react.js";
import * as VueSdk from "../dist/vue.js";
import * as SvelteSdk from "../dist/svelte.js";
import * as ElementSdk from "../dist/element.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const wasmPath = path.resolve(__dirname, "../pkg/oxpage_wasm_bg.wasm");
const samplesDir = path.resolve(__dirname, "../../../examples/samples");

async function waitFor(predicate, timeoutMs = 5000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    if (predicate()) return;
    await new Promise((r) => setTimeout(r, 15));
  }
  throw new Error("Timed out waiting for condition");
}

test("OxPageSessionController manages PPTX/XLSX lifecycle, pagination, viewport & PDF/PNG export", async () => {
  const wasm = await readFile(wasmPath);
  const pptxBytes = await readFile(path.join(samplesDir, "oxpage-launch-deck-en.pptx"));
  const xlsxBytes = await readFile(path.join(samplesDir, "oxpage-benchmark-en.xlsx"));

  const ctrl = new OxPageSessionController({ wasm });
  const snapshots = [];
  const unsub = ctrl.subscribe((s) => snapshots.push(s));

  try {
    await ctrl.open({ filename: "oxpage-launch-deck-en.pptx", data: pptxBytes });
    const s1 = ctrl.getState();
    assert.equal(s1.ready, true);
    assert.equal(s1.loading, false);
    assert.equal(s1.error, null);
    assert.equal(s1.kind, "pptx");
    assert.equal(s1.pageCount, 4);
    assert.equal(s1.currentPage, 0);
    assert.ok(s1.svg.includes("<svg"));

    await ctrl.nextPage();
    assert.equal(ctrl.getState().currentPage, 1);

    ctrl.setZoom(1.4);
    assert.equal(ctrl.getState().zoom, 1.4);
    ctrl.setZoom(99);
    assert.equal(ctrl.getState().zoom, 2.5);

    const pdf = await ctrl.exportPdf();
    assert.equal(new TextDecoder().decode(pdf.slice(0, 8)), "%PDF-1.7");

    const png = await ctrl.exportPng(0, 96);
    assert.deepEqual(Array.from(png.slice(0, 4)), [0x89, 0x50, 0x4e, 0x47]);

    // Switch to XLSX & test virtual viewport
    await ctrl.open({ filename: "oxpage-benchmark-en.xlsx", data: xlsxBytes });
    assert.equal(ctrl.getState().kind, "xlsx");
    assert.ok(ctrl.getState().sheetNames.length >= 2);
    await ctrl.setSheet(1);
    assert.equal(ctrl.getState().sheetMode, "viewport");
    assert.equal(ctrl.getState().currentSheet, 1);
    assert.ok(ctrl.getState().svg.includes("<svg"));
    assert.ok(snapshots.length >= 4);
  } finally {
    unsub();
    await ctrl.dispose();
  }
});

test("oxpage/vue composable useOxPageDocument reactively renders DOCX & exports PDF inside effectScope", async () => {
  const wasm = await readFile(wasmPath);
  const docxBytes = await readFile(path.join(samplesDir, "oxpage-whitepaper-en.docx"));

  assert.equal(typeof VueSdk.useOxPage, "function");
  assert.equal(typeof VueSdk.useOxPageDocument, "function");
  assert.equal(VueSdk.OxPageViewer.name, "OxPageViewer");

  const scope = effectScope();
  let docApi;
  const sourceRef = ref({ filename: "oxpage-whitepaper-en.docx", data: docxBytes });

  scope.run(() => {
    docApi = VueSdk.useOxPageDocument(sourceRef, { wasm });
  });

  try {
    await waitFor(() => !docApi.loading.value && docApi.pageCount.value >= 2);
    await nextTick();
    assert.equal(docApi.kind.value, "docx");
    assert.ok(docApi.svg.value.includes("<svg"));
    assert.ok(docApi.svg.value.includes("Pure-Rust"));

    await docApi.goToPage(1);
    assert.equal(docApi.currentPage.value, 1);

    const pdf = await docApi.exportPdf();
    assert.equal(new TextDecoder().decode(pdf.slice(0, 8)), "%PDF-1.7");
  } finally {
    scope.stop();
  }
});

test("oxpage/svelte store adheres to Svelte subscribe contract and renders CSV to SVG/PDF", async () => {
  const wasm = await readFile(wasmPath);
  const csvBytes = await readFile(path.join(samplesDir, "revenue-summary.csv"));

  assert.equal(typeof SvelteSdk.createOxPageStore, "function");
  assert.equal(typeof SvelteSdk.oxpageViewer, "function");

  const store = SvelteSdk.createOxPageStore({ wasm });
  let latest = null;
  let callCount = 0;
  const unsub = store.subscribe((value) => {
    latest = value;
    callCount += 1;
  });

  // Svelte store contract: subscribe invokes callback synchronously on registration
  assert.equal(callCount, 1);
  assert.equal(latest.ready, false);

  try {
    await store.open({ filename: "revenue-summary.csv", data: csvBytes });
    assert.equal(latest.ready, true);
    assert.equal(latest.kind, "xlsx");
    assert.ok(latest.svg.includes("Enterprise"));

    const pdf = await store.exportPdf();
    assert.equal(new TextDecoder().decode(pdf.slice(0, 8)), "%PDF-1.7");
  } finally {
    unsub();
    await store.dispose();
  }
});

test("oxpage/react and oxpage/element are SSR-safe and expose complete public APIs", () => {
  assert.equal(typeof ReactSdk.useOxPage, "function");
  assert.equal(typeof ReactSdk.useOxPageDocument, "function");
  assert.equal(typeof ReactSdk.OxPageViewer, "function");

  // React element creation is SSR-safe
  const el = React.createElement(ReactSdk.OxPageViewer, { src: null, toolbar: true });
  assert.equal(el.type, ReactSdk.OxPageViewer);

  // Web Component module imports and registers safely in SSR / Node (no-op without customElements)
  assert.equal(typeof ElementSdk.defineOxPageElement, "function");
  assert.equal(typeof ElementSdk.OxPageViewerElement, "function");
  assert.deepEqual(ElementSdk.OxPageViewerElement.observedAttributes, [
    "src",
    "page",
    "zoom",
    "toolbar",
    "fonts",
    "password",
  ]);
  ElementSdk.defineOxPageElement();
});

test("Codex P1 regressions: sideEffects, Worker timeout/error, stale SVG purge, close() & Vue SSR/null-src", async () => {
  const pkgJson = JSON.parse(await readFile(path.resolve(__dirname, "../package.json"), "utf8"));
  assert.ok(
    Array.isArray(pkgJson.sideEffects) && pkgJson.sideEffects.includes("./dist/worker-entry.js"),
    "package.json sideEffects must preserve ./dist/worker-entry.js for bundlers",
  );

  // Worker client timeout & dead-state rejection
  const { createOxPageWorker } = await import("../dist/worker-client.js");
  const listeners = new Map();
  let closed = false;
  const silentPort = {
    postMessage() {},
    addEventListener(type, fn) {
      listeners.set(type, fn);
    },
    removeEventListener(type) {
      listeners.delete(type);
    },
    close() {
      closed = true;
    },
  };
  await assert.rejects(
    () => createOxPageWorker({ worker: silentPort, initTimeoutMs: 40 }),
    /timed out/,
  );
  assert.equal(closed, true, "timed-out worker port must be closed on cleanup");

  // Controller close() and stale-SVG purge on failed open
  const wasm = await readFile(wasmPath);
  const csvBytes = await readFile(path.join(samplesDir, "revenue-summary.csv"));
  const ctrl = new OxPageSessionController({ wasm });
  try {
    await ctrl.open({ filename: "revenue-summary.csv", data: csvBytes });
    assert.ok(ctrl.getState().svg.includes("<svg"));
    // Opening an unsupported file must clear previous SVG & pageCount immediately
    await ctrl.open({ filename: "broken.pdf", data: new Uint8Array([1, 2, 3]) });
    assert.equal(ctrl.getState().svg, "");
    assert.equal(ctrl.getState().pageCount, 0);
    assert.ok(ctrl.getState().error);

    // Re-open then close() must clear state & release handle
    await ctrl.open({ filename: "revenue-summary.csv", data: csvBytes });
    assert.ok(ctrl.getState().svg.includes("<svg"));
    await ctrl.close();
    assert.equal(ctrl.getState().svg, "");
    assert.equal(ctrl.getState().pageCount, 0);
    assert.equal(ctrl.handle, null);
  } finally {
    await ctrl.dispose();
  }

  // Vue useOxPage is SSR-safe in Node when no explicit wasm is passed (does not reject/crash)
  const ssrScope = effectScope();
  let vueEngineApi;
  ssrScope.run(() => {
    vueEngineApi = VueSdk.useOxPage();
  });
  await new Promise((r) => setTimeout(r, 30));
  assert.equal(vueEngineApi.error.value, null);
  ssrScope.stop();

  // Vue useOxPageDocument clears state when source ref becomes null
  const scope = effectScope();
  const srcRef = ref({ filename: "revenue-summary.csv", data: csvBytes });
  let vueDoc;
  scope.run(() => {
    vueDoc = VueSdk.useOxPageDocument(srcRef, { wasm });
  });
  try {
    await waitFor(() => !vueDoc.loading.value && vueDoc.pageCount.value >= 1);
    srcRef.value = null;
    await waitFor(() => vueDoc.pageCount.value === 0 && vueDoc.svg.value === "");
    assert.equal(vueDoc.svg.value, "");
  } finally {
    scope.stop();
  }
});
