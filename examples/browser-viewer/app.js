import { createOxDoc } from "./wasm/dist/index.js";

const docInput = document.getElementById("doc-input");
const fontInput = document.getElementById("font-input");
const fontLabel = document.getElementById("font-label");
const statusText = document.getElementById("status-text");
const dropzone = document.getElementById("dropzone");
const stage = document.getElementById("stage");
const sheetBar = document.getElementById("sheet-bar");
const sheetTabs = document.getElementById("sheet-tabs");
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

let engine = null;
let activeDoc = null;
let activeFilename = "";
let activeSample = "";
let sampleLang = "en";
let currentPage = 0;
let currentSheet = 0;
let sheetMode = "print"; // "print" | "viewport"
let zoom = 1.0;

const SAMPLES_BY_LANG = {
  en: {
    docx: "oxdoc-whitepaper-en.docx",
    pptx: "oxdoc-launch-deck-en.pptx",
    xlsx: "oxdoc-benchmark-en.xlsx",
  },
  zh: {
    docx: "oxdoc-whitepaper-zh.docx",
    pptx: "oxdoc-launch-deck-zh.pptx",
    xlsx: "oxdoc-benchmark-zh.xlsx",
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

function updateSamplePills() {
  for (const btn of document.querySelectorAll("button[data-sample]")) {
    const isCurrent = btn.getAttribute("data-sample") === activeSample;
    btn.classList.toggle("active-pill", isCurrent);
  }
  for (const btn of document.querySelectorAll("button[data-sample-kind]")) {
    const kind = btn.getAttribute("data-sample-kind");
    const target = SAMPLES_BY_LANG[sampleLang]?.[kind];
    btn.classList.toggle("active-pill", target === activeSample);
  }
  const langBtn = document.getElementById("btn-lang");
  if (langBtn) {
    langBtn.textContent = sampleLang === "en" ? "Samples: EN" : "样例: 中文";
  }
}

function renderSheetBar() {
  if (!activeDoc || activeDoc.kind !== "xlsx") {
    sheetBar.classList.add("hidden");
    return;
  }
  sheetBar.classList.remove("hidden");
  sheetTabs.innerHTML = "";
  activeDoc.sheetNames.forEach((name, idx) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.textContent = name;
    if (idx === currentSheet && sheetMode === "viewport") {
      btn.classList.add("active-pill");
    }
    btn.addEventListener("click", () => {
      currentSheet = idx;
      sheetMode = "viewport";
      renderCurrentView();
    });
    sheetTabs.appendChild(btn);
  });
  btnModePrint.classList.toggle("active-pill", sheetMode === "print");
  btnModeViewport.classList.toggle("active-pill", sheetMode === "viewport");
}

function updateControls() {
  const hasDoc = Boolean(activeDoc && activeDoc.pageCount > 0);
  const pagingEnabled = hasDoc && !(activeDoc.kind === "xlsx" && sheetMode === "viewport");
  btnPrev.disabled = !pagingEnabled || currentPage <= 0;
  btnNext.disabled = !pagingEnabled || currentPage >= activeDoc.pageCount - 1;
  btnZoomOut.disabled = !hasDoc || zoom <= 0.5;
  btnZoomIn.disabled = !hasDoc || zoom >= 2.5;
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
          widthPt: 880,
          heightPt: 460,
        })
      : activeDoc.renderPageSvg(currentPage);
  const renderMs = (performance.now() - t0).toFixed(1);

  stage.innerHTML = svg;
  stage.style.transform = `scale(${zoom})`;
  stage.classList.remove("hidden");
  dropzone.classList.add("hidden");
  renderSheetBar();
  updateControls();
  updateSamplePills();

  const openInfo = openMs !== null ? ` · Parse + Layout ${openMs} ms` : "";
  const modeInfo =
    activeDoc.kind === "xlsx" && sheetMode === "viewport"
      ? `Sheet "${activeDoc.sheetNames[currentSheet] ?? currentSheet + 1}" (Viewport)`
      : `Page ${currentPage + 1} / ${activeDoc.pageCount}`;
  statusText.textContent = `${activeFilename} (${activeDoc.kind.toUpperCase()}) · ${modeInfo}${openInfo} · SVG ${renderMs} ms`;
}

async function openBytes(filename, bytes, sampleId = "") {
  if (!engine) return;
  statusText.textContent = `Parsing and laying out ${filename}...`;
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
    statusText.textContent = `Failed to open ${filename}: ${err instanceof Error ? err.message : String(err)}`;
  }
}

async function loadSample(sampleName) {
  statusText.textContent = `Fetching sample ${sampleName}...`;
  const res = await fetch(`./samples/${sampleName}`);
  if (!res.ok) {
    statusText.textContent = `Could not load sample ${sampleName} (HTTP ${res.status})`;
    return;
  }
  const bytes = new Uint8Array(await res.arrayBuffer());
  await openBytes(sampleName, bytes, sampleName);
}

async function boot() {
  const t0 = performance.now();
  engine = await createOxDoc();
  const ms = (performance.now() - t0).toFixed(1);
  statusText.textContent = `oxdoc WASM engine ready (${ms} ms) · Pick a sample or drop any Office file`;
}

for (const btn of document.querySelectorAll("button[data-sample]")) {
  btn.addEventListener("click", () => {
    const name = btn.getAttribute("data-sample");
    if (name) void loadSample(name);
  });
}

for (const btn of document.querySelectorAll("button[data-sample-kind]")) {
  btn.addEventListener("click", () => {
    const kind = btn.getAttribute("data-sample-kind");
    const name = SAMPLES_BY_LANG[sampleLang]?.[kind];
    if (name) void loadSample(name);
  });
}

document.getElementById("btn-lang")?.addEventListener("click", () => {
  const prevKind = Object.entries(SAMPLES_BY_LANG[sampleLang]).find(([, v]) => v === activeSample)?.[0];
  sampleLang = sampleLang === "en" ? "zh" : "en";
  updateSamplePills();
  if (prevKind) {
    void loadSample(SAMPLES_BY_LANG[sampleLang][prevKind]);
  }
});
updateSamplePills();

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
  statusText.textContent = `Loaded ${count} font face(s) into WebAssembly — reopen document to apply`;
  fontInput.value = "";
});

document.getElementById("hero-open-btn").addEventListener("click", () => docInput.click());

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
  zoom = Math.min(2.5, Number((zoom + 0.15).toFixed(2)));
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

for (const ev of ["dragenter", "dragover"]) {
  window.addEventListener(ev, (e) => {
    e.preventDefault();
    dropzone.classList.add("dragover");
  });
}
for (const ev of ["dragleave", "drop"]) {
  window.addEventListener(ev, (e) => {
    e.preventDefault();
    dropzone.classList.remove("dragover");
  });
}
window.addEventListener("drop", async (e) => {
  const file = e.dataTransfer?.files?.[0];
  if (!file) return;
  await openBytes(file.name, new Uint8Array(await file.arrayBuffer()));
});

void boot();
