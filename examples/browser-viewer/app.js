import { createOxDoc } from "./wasm/dist/index.js";

const docInput = document.getElementById("doc-input");
const fontInput = document.getElementById("font-input");
const fontLabel = document.getElementById("font-label");
const docNameEl = document.getElementById("doc-name");
const speedPill = document.getElementById("speed-pill");
const loadingState = document.getElementById("loading-state");
const stage = document.getElementById("stage");
const floatingDock = document.getElementById("floating-dock");
const dropOverlay = document.getElementById("drop-overlay");
const sheetStrip = document.getElementById("sheet-strip");
const modeStrip = document.getElementById("mode-strip");
const btnModePrint = document.getElementById("btn-mode-print");
const btnModeViewport = document.getElementById("btn-mode-viewport");
const btnPrev = document.getElementById("btn-prev");
const btnNext = document.getElementById("btn-next");
const btnZoomOut = document.getElementById("btn-zoom-out");
const btnZoomIn = document.getElementById("btn-zoom-in");
const btnExportPng = document.getElementById("btn-export-png");
const btnExportPdf = document.getElementById("btn-export-pdf");
const pageIndicator = document.getElementById("page-indicator");
const zoomIndicator = document.getElementById("zoom-indicator");
const langBtn = document.getElementById("btn-lang");

let engine = null;
let activeDoc = null;
let activeFilename = "";
let activeSample = "";
let sampleLang = "en";
let currentPage = 0;
let currentSheet = 0;
let sheetMode = "print"; // "print" | "viewport"
let zoom = 1.0;
let dragDepth = 0;

const SAMPLES_BY_LANG = {
  en: {
    pptx: "oxdoc-launch-deck-en.pptx",
    xlsx: "oxdoc-benchmark-en.xlsx",
    docx: "oxdoc-whitepaper-en.docx",
  },
  zh: {
    pptx: "oxdoc-launch-deck-zh.pptx",
    xlsx: "oxdoc-benchmark-zh.xlsx",
    docx: "oxdoc-whitepaper-zh.docx",
  },
};

function downloadBlob(bytes, filename, mime) {
  const blob = new Blob([bytes], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

function syncNavState() {
  for (const btn of document.querySelectorAll(".seg-btn[data-sample]")) {
    btn.classList.toggle("active", btn.getAttribute("data-sample") === activeSample);
  }
  for (const btn of document.querySelectorAll(".seg-btn[data-sample-kind]")) {
    const kind = btn.getAttribute("data-sample-kind");
    btn.classList.toggle("active", SAMPLES_BY_LANG[sampleLang]?.[kind] === activeSample);
  }
  if (langBtn) {
    langBtn.textContent = sampleLang === "en" ? "EN" : "中文";
  }
}

function syncSheetControls() {
  if (!activeDoc || activeDoc.kind !== "xlsx") {
    sheetStrip.classList.add("hidden");
    modeStrip.classList.add("hidden");
    return;
  }
  modeStrip.classList.remove("hidden");
  btnModePrint.classList.toggle("active", sheetMode === "print");
  btnModeViewport.classList.toggle("active", sheetMode === "viewport");

  if (activeDoc.sheetNames.length > 1) {
    sheetStrip.classList.remove("hidden");
    sheetStrip.innerHTML = "";
    activeDoc.sheetNames.forEach((name, idx) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "mini-pill" + (idx === currentSheet && sheetMode === "viewport" ? " active" : "");
      btn.textContent = name;
      btn.addEventListener("click", () => {
        currentSheet = idx;
        sheetMode = "viewport";
        renderCurrentView();
      });
      sheetStrip.appendChild(btn);
    });
  } else {
    sheetStrip.classList.add("hidden");
  }
}

function syncDockControls() {
  const hasDoc = Boolean(activeDoc && activeDoc.pageCount > 0);
  const pagingEnabled = hasDoc && !(activeDoc.kind === "xlsx" && sheetMode === "viewport");

  floatingDock.classList.toggle("hidden", !hasDoc);
  btnPrev.disabled = !pagingEnabled || currentPage <= 0;
  btnNext.disabled = !pagingEnabled || currentPage >= activeDoc.pageCount - 1;
  btnZoomOut.disabled = !hasDoc || zoom <= 0.5;
  btnZoomIn.disabled = !hasDoc || zoom >= 2.2;
  btnExportPng.disabled = !hasDoc;
  btnExportPdf.disabled = !hasDoc;

  pageIndicator.textContent = pagingEnabled
    ? `${currentPage + 1} / ${activeDoc.pageCount}`
    : hasDoc
      ? `Sheet ${currentSheet + 1}`
      : "0 / 0";
  zoomIndicator.textContent = `${Math.round(zoom * 100)}%`;
}

function renderCurrentView(openMs = null) {
  if (!activeDoc) return;
  const t0 = performance.now();
  const svg =
    activeDoc.kind === "xlsx" && sheetMode === "viewport"
      ? activeDoc.renderSheetViewportSvg(currentSheet, {
          scrollX: 0,
          scrollY: 0,
          widthPt: 920,
          heightPt: 520,
        })
      : activeDoc.renderPageSvg(currentPage);
  const renderMs = (performance.now() - t0).toFixed(1);

  stage.innerHTML = svg;
  stage.style.transform = `scale(${zoom})`;
  stage.classList.remove("hidden");
  loadingState.classList.add("hidden");

  docNameEl.textContent = activeFilename;
  speedPill.textContent =
    openMs !== null ? `${openMs} ms parse · ${renderMs} ms SVG` : `${renderMs} ms SVG`;
  speedPill.classList.remove("hidden");

  syncNavState();
  syncSheetControls();
  syncDockControls();
}

async function openBytes(filename, bytes, sampleId = "") {
  if (!engine) return;
  docNameEl.textContent = `Rendering ${filename}...`;
  try {
    if (activeDoc) {
      activeDoc.dispose();
      activeDoc = null;
    }
    const t0 = performance.now();
    activeDoc = await engine.open(filename, bytes);
    const openMs = (performance.now() - t0).toFixed(1);
    activeFilename = filename;
    activeSample = sampleId;
    currentPage = 0;
    currentSheet = 0;
    sheetMode = "print";
    zoom = 1.0;
    renderCurrentView(openMs);
  } catch (err) {
    docNameEl.textContent = `Error: ${err instanceof Error ? err.message : String(err)}`;
    speedPill.classList.add("hidden");
  }
}

async function loadSample(sampleName) {
  const res = await fetch(`./samples/${sampleName}`);
  if (!res.ok) {
    docNameEl.textContent = `Could not fetch ${sampleName} (HTTP ${res.status})`;
    return;
  }
  const bytes = new Uint8Array(await res.arrayBuffer());
  await openBytes(sampleName, bytes, sampleName);
}

async function boot() {
  engine = await createOxDoc();
  syncNavState();
  // Auto-load the launch deck immediately for a zero-click first impression
  await loadSample(SAMPLES_BY_LANG[sampleLang].pptx);
}

for (const btn of document.querySelectorAll(".seg-btn[data-sample]")) {
  btn.addEventListener("click", () => {
    const name = btn.getAttribute("data-sample");
    if (name) void loadSample(name);
  });
}

for (const btn of document.querySelectorAll(".seg-btn[data-sample-kind]")) {
  btn.addEventListener("click", () => {
    const kind = btn.getAttribute("data-sample-kind");
    const name = SAMPLES_BY_LANG[sampleLang]?.[kind];
    if (name) void loadSample(name);
  });
}

langBtn?.addEventListener("click", () => {
  const prevKind = Object.entries(SAMPLES_BY_LANG[sampleLang]).find(([, v]) => v === activeSample)?.[0];
  sampleLang = sampleLang === "en" ? "zh" : "en";
  syncNavState();
  if (prevKind) {
    void loadSample(SAMPLES_BY_LANG[sampleLang][prevKind]);
  }
});

docInput.addEventListener("change", async () => {
  const file = docInput.files?.[0];
  if (!file) return;
  await openBytes(file.name, new Uint8Array(await file.arrayBuffer()));
  docInput.value = "";
});

fontInput.addEventListener("change", async () => {
  if (!engine || !fontInput.files?.length) return;
  let count = engine.fontFaceCount;
  for (const file of fontInput.files) {
    count = await engine.loadFont(file);
  }
  fontLabel.textContent = `Fonts (${count})`;
  fontInput.value = "";
});

btnModePrint.addEventListener("click", () => {
  sheetMode = "print";
  renderCurrentView();
});

btnModeViewport.addEventListener("click", () => {
  sheetMode = "viewport";
  renderCurrentView();
});

btnPrev.addEventListener("click", () => {
  if (currentPage > 0) {
    currentPage -= 1;
    renderCurrentView();
  }
});

btnNext.addEventListener("click", () => {
  if (activeDoc && currentPage + 1 < activeDoc.pageCount) {
    currentPage += 1;
    renderCurrentView();
  }
});

btnZoomOut.addEventListener("click", () => {
  zoom = Math.max(0.5, Number((zoom - 0.15).toFixed(2)));
  renderCurrentView();
});

btnZoomIn.addEventListener("click", () => {
  zoom = Math.min(2.2, Number((zoom + 0.15).toFixed(2)));
  renderCurrentView();
});

btnExportPng.addEventListener("click", () => {
  if (!activeDoc) return;
  const png = activeDoc.renderPagePng(currentPage, 150);
  downloadBlob(png, `${activeFilename}.page-${currentPage + 1}.png`, "image/png");
});

btnExportPdf.addEventListener("click", () => {
  if (!activeDoc) return;
  const pdf = activeDoc.exportPdf();
  downloadBlob(pdf, `${activeFilename}.pdf`, "application/pdf");
});

window.addEventListener("keydown", (e) => {
  if (!activeDoc || sheetMode === "viewport") return;
  if (e.key === "ArrowRight" && currentPage + 1 < activeDoc.pageCount) {
    currentPage += 1;
    renderCurrentView();
  } else if (e.key === "ArrowLeft" && currentPage > 0) {
    currentPage -= 1;
    renderCurrentView();
  }
});

window.addEventListener("dragenter", (e) => {
  e.preventDefault();
  dragDepth += 1;
  dropOverlay.classList.remove("hidden");
});
window.addEventListener("dragover", (e) => {
  e.preventDefault();
});
window.addEventListener("dragleave", () => {
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) dropOverlay.classList.add("hidden");
});
window.addEventListener("drop", async (e) => {
  e.preventDefault();
  dragDepth = 0;
  dropOverlay.classList.add("hidden");
  const file = e.dataTransfer?.files?.[0];
  if (!file) return;
  await openBytes(file.name, new Uint8Array(await file.arrayBuffer()));
});

void boot();
