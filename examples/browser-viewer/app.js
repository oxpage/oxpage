import { createOxDoc } from "/packages/wasm/dist/index.js";

const docInput = document.getElementById("doc-input");
const fontInput = document.getElementById("font-input");
const fontLabel = document.getElementById("font-label");
const statusText = document.getElementById("status-text");
const dropzone = document.getElementById("dropzone");
const stage = document.getElementById("stage");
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
let currentPage = 0;
let zoom = 1.0;

function downloadBlob(bytes, filename, mime) {
  const blob = new Blob([bytes], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

function updateControls() {
  const hasDoc = Boolean(activeDoc && activeDoc.pageCount > 0);
  btnPrev.disabled = !hasDoc || currentPage <= 0;
  btnNext.disabled = !hasDoc || currentPage >= activeDoc.pageCount - 1;
  btnZoomOut.disabled = !hasDoc || zoom <= 0.5;
  btnZoomIn.disabled = !hasDoc || zoom >= 2.5;
  btnExportPng.disabled = !hasDoc;
  btnExportPdf.disabled = !hasDoc;
  pageIndicator.textContent = hasDoc ? `${currentPage + 1} / ${activeDoc.pageCount}` : "0 / 0";
  zoomIndicator.textContent = `${Math.round(zoom * 100)}%`;
}

function renderCurrentPage() {
  if (!activeDoc) return;
  const t0 = performance.now();
  const svg = activeDoc.renderPageSvg(currentPage);
  const ms = (performance.now() - t0).toFixed(1);
  stage.innerHTML = svg;
  stage.style.transform = `scale(${zoom})`;
  stage.classList.remove("hidden");
  dropzone.classList.add("hidden");
  updateControls();
  statusText.textContent = `${activeFilename} (${activeDoc.kind.toUpperCase()}) · 第 ${currentPage + 1}/${activeDoc.pageCount} 页 · SVG 渲染 ${ms} ms`;
}

async function openBytes(filename, bytes) {
  if (!engine) return;
  statusText.textContent = `正在解析并排版 ${filename}...`;
  try {
    if (activeDoc) {
      activeDoc.dispose();
      activeDoc = null;
    }
    const t0 = performance.now();
    activeDoc = await engine.open(filename, bytes);
    const ms = (performance.now() - t0).toFixed(1);
    activeFilename = filename;
    currentPage = 0;
    zoom = 1.0;
    renderCurrentPage();
    statusText.textContent = `${filename} (${activeDoc.kind.toUpperCase()}) · 共 ${activeDoc.pageCount} 页 · 解析排版 ${ms} ms`;
  } catch (err) {
    statusText.textContent = `打开失败：${err instanceof Error ? err.message : String(err)}`;
  }
}

async function loadBuiltInCsvSample() {
  const sample = [
    "Region,Product Line,Q1 Revenue,Q2 Revenue,Q3 Revenue,YoY Growth",
    "East China,Enterprise SaaS,1280000,1420000,1680000,31.2%",
    "North China,Private Cloud,940000,1050000,1190000,26.6%",
    "South China,WASM SDK,620000,740000,890000,43.5%",
    "Global,OEM License,510000,580000,660000,29.4%",
    "Total,All Lines,3350000,3790000,4420000,31.9%",
  ].join("\n");
  await openBytes("oxdoc-revenue-report.csv", new TextEncoder().encode(sample));
}

async function boot() {
  const t0 = performance.now();
  engine = await createOxDoc();
  const ms = (performance.now() - t0).toFixed(1);
  statusText.textContent = `oxdoc WASM 引擎就绪（初始化 ${ms} ms）· 请选择或拖放文档`;
}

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
  fontLabel.textContent = `加载字体 (${count})`;
  statusText.textContent = `已加载 ${count} 个字体字面，重新打开文档即可生效`;
  fontInput.value = "";
});

document.getElementById("hero-open-btn").addEventListener("click", () => docInput.click());
document.getElementById("hero-csv-btn").addEventListener("click", () => void loadBuiltInCsvSample());
document.getElementById("btn-sample-csv").addEventListener("click", () => void loadBuiltInCsvSample());

btnPrev.addEventListener("click", () => {
  if (currentPage > 0) {
    currentPage -= 1;
    renderCurrentPage();
  }
});
btnNext.addEventListener("click", () => {
  if (activeDoc && currentPage + 1 < activeDoc.pageCount) {
    currentPage += 1;
    renderCurrentPage();
  }
});
btnZoomOut.addEventListener("click", () => {
  zoom = Math.max(0.5, Number((zoom - 0.15).toFixed(2)));
  renderCurrentPage();
});
btnZoomIn.addEventListener("click", () => {
  zoom = Math.min(2.5, Number((zoom + 0.15).toFixed(2)));
  renderCurrentPage();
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
