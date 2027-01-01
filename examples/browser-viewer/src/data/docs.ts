import type { CodeTab } from "./catalog";
import type { Lang } from "./i18n";

export interface DocSection {
  id: string;
  title: string;
  paragraphs?: string[];
  bullets?: string[];
  callout?: { title: string; body: string };
  table?: { headers: string[]; rows: string[][] };
  codeTabs?: CodeTab[];
}

export interface DocPage {
  slug: string;
  group: string;
  badge: string;
  shortTitle: string;
  title: string;
  lead: string;
  sections: DocSection[];
}

export interface DocsBundle {
  groups: { id: string; label: string }[];
  pages: DocPage[];
}

export const DOCS_CONTENT: Record<Lang, DocsBundle> = {
  en: {
    groups: [
      { id: "start", label: "Getting Started" },
      { id: "sdk", label: "SDK & CLI" },
      { id: "arch", label: "Architecture" },
    ],
    pages: [
      {
        slug: "quick-start",
        group: "start",
        badge: "5-Min Guide",
        shortTitle: "Quick Start",
        title: "Quick Start",
        lead: "Render DOCX, PPTX, XLSX, CSV, WPS, and legacy Office to SVG, PNG, and vector PDF in pure Rust or browser WASM — no LibreOffice or AGPL.",
        sections: [
          {
            id: "why",
            title: "Why oxpage?",
            paragraphs: [
              "Replaces headless LibreOffice (~600 MB, ~1s startup) and AGPL suites with a #![forbid(unsafe_code)] Rust workspace under MIT OR Apache-2.0.",
            ],
            callout: {
              title: "Single ScenePage IR",
              body: "SVG, PNG (tiny-skia), and vector PDF 1.7 (pdf-writer) share one layout tree — identical line wraps, charts, and pagination everywhere.",
            },
          },
          {
            id: "rust-install",
            title: "Rust (3 Lines)",
            paragraphs: ["Install oxpage v0.8.0 from crates.io (cargo add oxpage) to parse, stream first pages, and export with automatic font loading:"],
            codeTabs: [
              {
                label: "Rust",
                code: `// cargo add oxpage
let mut doc = oxpage::open("examples/samples/oxpage-whitepaper-en.docx")?;
doc.export_pdf("whitepaper.pdf")?;
doc.export_pngs("./out", 150.0)?;`,
              },
              {
                label: "Streaming (First Page)",
                code: `let engine = oxpage::Engine::new();
// Progressive page streaming: stop right after page 1 for instant first-screen preview
engine.stream_pages("report.docx", |page_idx, page| {
    let svg = oxpage::render_page_svg(&page);
    std::fs::write(format!("page_{page_idx}.svg"), svg)?;
    Ok(std::ops::ControlFlow::Continue(())) // or Break(()) after page 0
})?;`,
              },
              {
                label: "Reuse Fonts (Batch)",
                code: `let mut engine = oxpage::Engine::new();
engine.load_font_dir("./fonts");

for path in ["report.docx", "deck.pptx", "model.xlsx"] {
    let mut doc = engine.open(path)?;
    doc.export_pdf(format!("{path}.pdf"))?;
}`,
              },
            ],
          },
          {
            id: "formats",
            title: "Supported Formats",
            table: {
              headers: ["Format", "Extensions", "Status", "Highlights"],
              rows: [
                ["Word", ".docx", "Production", "OpenType shaping, CJK kinsoku & Founder fonts, vertical cells/textboxes, watermarks, cross-page tables, read-only checkboxes (SDT / ffData), streaming first-page pagination, OMML math"],
                ["Slides", ".pptx", "Production", "187 preset shapes, gradient WordArt & per-run effects, 12-family uncached SmartArt auto-layout, video/audio poster badges, 3D/Bubble/Stock/Surface & ChartEx, EMF/WMF/SVG"],
                ["Sheets", ".xlsx, .xlsm", "Production", "1M-row columnar SoA grid, 160+ Excel 365 & financial/statistical formulas + spill, cross-sheet DependencyGraph incremental recalculation, structured table autofill, multi-level PivotTables"],
                ["Charts", "c: & cx:chartSpace", "Shared", "Column/Bar/Line/Area/Pie/Scatter/Radar/Combo + 3D extruded + Bubble, OHLC Stock, 3D/2D Surface + ChartEx (Waterfall/Funnel/Treemap/Sunburst/Box/Pareto) + trendlines & X/Y error bars"],
                ["CSV/TSV", ".csv, .tsv", "Production", "Automatic UTF-8 / GBK detection via chardetng"],
                ["Encrypted", "OOXML + Legacy", "Production", "MS-OFFCRYPTO Standard & Agile AES (OOXML) + MD5/SHA-1 RC4 (.doc/.xls/.ppt) password decryption"],
                ["WPS", ".wps, .et, .dps", "Supported", "Automatic OOXML ZIP / OLE2 container routing"],
                ["Legacy", ".doc, .xls, .ppt", "Supported", "Pure-Rust CFBF/OLE2 decoders: WW8 (fonts/PAPX/TAPX/SEPX/images/OLE), BIFF8 (styles/panes/images), PPT97-2003 (master/scheme/shapes/bullets)"],
                ["RTF & ODF", ".rtf, .odt, .ods, .odp", "Supported", "Pure-Rust RTF 1.5–1.9 (GBK/Unicode, tables, \\pict) and OpenDocument 1.2/1.3 Writer/Calc/Impress frontends"],
              ],
            },
          },
        ],
      },
      {
        slug: "formats",
        group: "start",
        badge: "16 Input · 3 Output",
        shortTitle: "Supported Formats",
        title: "Supported Formats",
        lead: "Input containers, output backends, and explicit non-goals in oxpage v0.8.0.",
        sections: [
          {
            id: "input-matrix",
            title: "Input Formats (16 Extensions + Encrypted Office)",
            table: {
              headers: ["Category", "Extensions", "Status", "Capabilities"],
              rows: [
                ["Word", ".docx", "Production", "Styles, rustybuzz shaping, CJK kinsoku & Founder font aliases, vertical cells/textboxes (tbRl/btLr/eaVert), header text/image watermarks, cross-page tables, read-only checkboxes (SDT / ffData), streaming pagination, DrawingML/VML, OMML"],
                ["Slides", ".pptx", "Production", "Master/Layout inheritance, 187 preset shapes, gradient WordArt + outline + per-run effects, 12-family uncached SmartArt auto-layout, embedded video/audio poster badges, linear-RGB, EMF/WMF/SVG"],
                ["Sheets", ".xlsx, .xlsm", "Production", "1M-row SoA grid, 160+ Excel 365 & financial/statistical formulas (VSTACK, HSTACK, XLOOKUP, XNPV, XIRR, MIRR, CUMIPMT, PEARSON, NORM.S.INV) + spill, multi-sheet DependencyGraph incremental recalc, structured table calculated-column autofill, ChartEx <cx:f> hydration, multi-level PivotTables, print header/footer codes"],
                ["Charts", "c: & cx:chartSpace", "Shared", "Column / Bar / Line / Area / Pie / Scatter / Radar / Combo + 3D extruded (bar3D, pie3D, area3D, line3D) + Bubble, OHLC/HLC Stock, 3D/2D Surface + ChartEx (Waterfall, Funnel, 2-level Treemap, Sunburst, Box & Whisker, Pareto) + trendlines (Eq/R²) & X/Y error bars"],
                ["CSV/TSV", ".csv, .tsv", "Production", "Auto UTF-8 / GBK detection into the spreadsheet layout engine"],
                ["Encrypted", ".docx / .pptx / .xlsx / Legacy", "Production", "Pure-Rust MS-OFFCRYPTO Standard & Agile AES decryption + legacy binary Office MD5/CryptoAPI RC4 decryption"],
                ["WPS", ".wps, .et, .dps", "Supported", "Magic-byte routing: modern WPS OOXML runs on the full production engine; legacy OLE2 falls back to pure-Rust binary decoders"],
                ["Legacy", ".doc, .xls, .ppt", "Supported", "Pure-Rust CFBF/OLE2 decoders: WW8 (fonts, PAPX/TAPX, SEPX, headers, PICF images, OLE MathType/charts), BIFF8 (palette, formats, panes, Escher images), PPT97-2003 (master bg, color schemes, 30+ shapes, bullets)"],
                ["RTF & ODF", ".rtf, .odt, .ods, .odp", "Supported", "Pure-Rust RTF 1.5–1.9 (styles, GBK/Unicode, tables, \\pict images) and OpenDocument 1.2/1.3 Writer/Calc/Impress frontends sharing the ScenePage IR"],
              ],
            },
          },
          {
            id: "output-matrix",
            title: "Output Backends",
            table: {
              headers: ["Output", "Backend", "Use Cases"],
              rows: [
                ["SVG", "oxpage-render", "Crisp web preview, thumbnails, virtual spreadsheet viewport, transparent selectable text overlay"],
                ["PNG", "tiny-skia (36–300 DPI)", "Thumbnails, visual regression, high-DPI rasterization"],
                ["PDF 1.7", "pdf-writer + subsetter", "Client or server vector PDF export with TrueType font subsetting (10×–20× smaller), /Outlines bookmark tree, clickable external URI links & internal #anchor GoTo links"],
              ],
            },
          },
          {
            id: "boundaries",
            title: "Non-Goals",
            bullets: [
              "PDF / OFD input parsing (exports PDF 1.7 only).",
              "VBA macro execution (.xlsm renders safely without running macros).",
              "Collaborative editing (focused strictly on layout & rendering).",
            ],
          },
        ],
      },
      {
        slug: "wasm-sdk",
        group: "sdk",
        badge: "oxpage",
        shortTitle: "Browser WASM SDK",
        title: "Browser WASM SDK (oxpage)",
        lead: "Zero-backend WebAssembly engine (~2.3 MB gzip) for SVG/PNG preview and vector PDF export.",
        sections: [
          {
            id: "build",
            title: "Build & Test",
            codeTabs: [
              {
                label: "Shell",
                code: `pnpm --dir packages/wasm install
pnpm --dir packages/wasm build
pnpm --dir packages/wasm test`,
              },
            ],
          },
          {
            id: "api",
            title: "TypeScript API Reference",
            paragraphs: [
              "Create a single OxPage engine instance per session so loaded TrueType/OpenType fonts are reused across documents. Call doc.dispose() when switching documents to immediately reclaim WASM heap memory.",
            ],
            codeTabs: [
              {
                label: "TypeScript",
                code: `import { createOxPage } from "oxpage";

const engine = await createOxPage({
  fonts: ["/fonts/NotoSansSC-Regular.ttf"], // optional on-demand fonts
});

const doc = await engine.openFile(file);
console.log(doc.kind, doc.pageCount, doc.sheetNames);

// 1. Standalone SVG with embedded images
container.innerHTML = doc.renderPageSvg(0);

// 2. Virtual-scrolled spreadsheet viewport
const vpSvg = doc.renderSheetViewportSvg(0, { widthPt: 920, heightPt: 520 });

// 3. PNG raster (150 DPI) or font-subsetted vector PDF 1.7
const png = doc.renderPagePng(0, 150);
const pdf = doc.exportPdf();

doc.dispose();`,
              },
              {
                label: "Web Worker (60fps)",
                code: `import { createOxPageWorker } from "oxpage";

// Runs WASM parsing, PNG rasterization & PDF export off the main UI thread
const worker = await createOxPageWorker({
  fonts: ["/fonts/NotoSansSC-Regular.ttf"],
});
const doc = await worker.openFile(file);
container.innerHTML = await doc.renderPageSvg(0);
const pdf = await doc.exportPdf();
await doc.dispose();`,
              },
            ],
            callout: {
              title: "WASM vs. Server",
              body: "Use WASM for zero-upload viewers and static hosting. Switch to native Rust server for DRM/watermarks, 1:1 mobile fonts, shared caching, or 50 MB+ files.",
            },
          },
          {
            id: "wasm-limitations",
            title: "Pure-WASM Limitations",
            table: {
              headers: ["Limit", "Browser Constraint", "Server Advantage"],
              rows: [
                ["Fonts", "Only desktop Chrome/Edge can opt in to OS fonts; mobile/Safari/Firefox use bundled open-source fonts.", "1:1 OS & corporate fonts on all devices."],
                ["Memory", "32-bit single-threaded WASM (~2.3 MB gzip); > 30–50 MB files may lag on mobile.", "Stable 50–500 MB rendering at ≤ 200 MB RAM."],
                ["Security", "Raw file bytes reach browser memory (DevTools can save source).", "Anti-download, dynamic watermarks & audit."],
                ["Caching", "Each viewer downloads and parses the file separately.", "Parse once, serve thousands from cache."],
                ["Scope", "Static Office/WPS preview only.", "PDF/OFD/CAD, PPTX animations & Univer editing."],
              ],
            },
          },
        ],
      },
      {
        slug: "frameworks",
        group: "sdk",
        badge: "React · Vue · Svelte",
        shortTitle: "Framework Guides",
        title: "Framework Guides",
        lead: "Copy-paste recipes for React 19, Next.js, Vue 3, Nuxt 3, Svelte 5, SvelteKit, and Vanilla TS.",
        sections: [
          {
            id: "bundler-setup",
            title: "Install & Vite Config",
            paragraphs: [
              "Add oxpage to optimizeDeps.exclude in Vite so the adjacent .wasm binary loads directly.",
            ],
            codeTabs: [
              {
                label: "Install",
                code: `npm install oxpage
# or
pnpm add oxpage`,
              },
              {
                label: "vite.config.ts",
                code: `import { defineConfig } from "vite";

export default defineConfig({
  optimizeDeps: {
    // Required so wasm-bindgen can resolve oxpage_wasm_bg.wasm cleanly
    exclude: ["oxpage"],
  },
  build: {
    target: "es2022",
  },
});`,
              },
            ],
            callout: {
              title: "Best Practice: Reuse One Engine & Always Dispose Handles",
              body: "Keep a single OxPage instance alive per page/session so loaded TTF/OTF fonts stay cached across documents, and call doc.dispose() whenever switching files or unmounting the component to immediately free WASM heap memory.",
            },
          },
          {
            id: "react-nextjs",
            title: "React 19 & Next.js (App Router)",
            paragraphs: [
              "For React SPA apps (Vite), initialize createOxPage() inside useEffect with a cancellation flag (safe under React StrictMode double-mount). In Next.js App Router, mark the component with \"use client\" and dynamically import oxpage inside useEffect so SSR never evaluates WebAssembly on the server.",
            ],
            codeTabs: [
              {
                label: "React 19 (Vite)",
                code: `import { useEffect, useRef, useState } from "react";
import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";

export function OfficeViewer() {
  const engineRef = useRef<OxPage | null>(null);
  const docRef = useRef<OxPageHandle | null>(null);
  const [svg, setSvg] = useState("");
  const [page, setPage] = useState(0);
  const [pageCount, setPageCount] = useState(0);

  useEffect(() => {
    let active = true;
    createOxPage().then((engine) => {
      if (active) engineRef.current = engine;
      else engine.dispose();
    });
    return () => {
      active = false;
      docRef.current?.dispose();
      engineRef.current?.dispose();
    };
  }, []);

  const handleFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file || !engineRef.current) return;
    docRef.current?.dispose();
    const doc = await engineRef.current.openFile(file);
    docRef.current = doc;
    setPage(0);
    setPageCount(doc.pageCount);
    setSvg(doc.renderPageSvg(0));
  };

  const goTo = (next: number) => {
    if (!docRef.current) return;
    setPage(next);
    setSvg(docRef.current.renderPageSvg(next));
  };

  const downloadPdf = () => {
    if (!docRef.current) return;
    const blob = new Blob([docRef.current.exportPdf()], { type: "application/pdf" });
    const url = URL.createObjectURL(blob);
    Object.assign(document.createElement("a"), { href: url, download: "output.pdf" }).click();
    URL.revokeObjectURL(url);
  };

  return (
    <div>
      <input type="file" accept=".docx,.pptx,.xlsx,.csv,.wps,.doc,.xls,.ppt" onChange={handleFile} />
      {pageCount > 0 && (
        <div>
          <button disabled={page <= 0} onClick={() => goTo(page - 1)}>Prev</button>
          <span>{page + 1} / {pageCount}</span>
          <button disabled={page + 1 >= pageCount} onClick={() => goTo(page + 1)}>Next</button>
          <button onClick={downloadPdf}>Export PDF</button>
        </div>
      )}
      <div dangerouslySetInnerHTML={{ __html: svg }} />
    </div>
  );
}`,
              },
              {
                label: "Next.js (App Router)",
                code: `"use client";

import { useEffect, useRef, useState } from "react";
import type { OxPage, OxPageHandle } from "oxpage";

export default function NextOfficeViewer() {
  const engineRef = useRef<OxPage | null>(null);
  const docRef = useRef<OxPageHandle | null>(null);
  const [svg, setSvg] = useState("");

  useEffect(() => {
    let active = true;
    // Dynamic import guarantees oxpage WASM only loads in the browser
    import("oxpage").then(async ({ createOxPage }) => {
      const engine = await createOxPage();
      if (active) engineRef.current = engine;
      else engine.dispose();
    });
    return () => {
      active = false;
      docRef.current?.dispose();
      engineRef.current?.dispose();
    };
  }, []);

  const onFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file || !engineRef.current) return;
    docRef.current?.dispose();
    docRef.current = await engineRef.current.openFile(file);
    setSvg(docRef.current.renderPageSvg(0));
  };

  return (
    <section>
      <input type="file" accept=".docx,.pptx,.xlsx,.csv" onChange={onFile} />
      <div dangerouslySetInnerHTML={{ __html: svg }} />
    </section>
  );
}`,
              },
            ],
          },
          {
            id: "vue-nuxt",
            title: "Vue 3 (<script setup>) & Nuxt 3",
            paragraphs: [
              "Store OxPage and OxPageHandle in shallowRef (never reactive/ref) so Vue does not wrap WASM class instances in a Proxy. Dispose handles in onBeforeUnmount.",
            ],
            codeTabs: [
              {
                label: "Vue 3 (<script setup>)",
                code: `<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";

const engine = shallowRef<OxPage | null>(null);
const doc = shallowRef<OxPageHandle | null>(null);
const svg = ref("");
const page = ref(0);
const pageCount = ref(0);

onMounted(async () => {
  engine.value = await createOxPage();
});

async function onFileChange(event: Event) {
  const file = (event.target as HTMLInputElement).files?.[0];
  if (!file || !engine.value) return;
  doc.value?.dispose();
  const handle = await engine.value.openFile(file);
  doc.value = handle;
  page.value = 0;
  pageCount.value = handle.pageCount;
  svg.value = handle.renderPageSvg(0);
}

function goTo(next: number) {
  if (!doc.value) return;
  page.value = next;
  svg.value = doc.value.renderPageSvg(next);
}

function exportPdf() {
  if (!doc.value) return;
  const blob = new Blob([doc.value.exportPdf()], { type: "application/pdf" });
  const url = URL.createObjectURL(blob);
  Object.assign(document.createElement("a"), { href: url, download: "output.pdf" }).click();
  URL.revokeObjectURL(url);
}

onBeforeUnmount(() => {
  doc.value?.dispose();
  engine.value?.dispose();
});
</script>

<template>
  <div>
    <input type="file" accept=".docx,.pptx,.xlsx,.csv,.wps,.doc,.xls,.ppt" @change="onFileChange" />
    <div v-if="pageCount > 0">
      <button :disabled="page <= 0" @click="goTo(page - 1)">Prev</button>
      <span>{{ page + 1 }} / {{ pageCount }}</span>
      <button :disabled="page + 1 >= pageCount" @click="goTo(page + 1)">Next</button>
      <button @click="exportPdf">Export PDF</button>
    </div>
    <div v-html="svg" />
  </div>
</template>`,
              },
              {
                label: "Nuxt 3",
                code: `<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import type { OxPage, OxPageHandle } from "oxpage";

const engine = shallowRef<OxPage | null>(null);
const doc = shallowRef<OxPageHandle | null>(null);
const svg = ref("");

onMounted(async () => {
  // Load WASM strictly on client after hydration
  const { createOxPage } = await import("oxpage");
  engine.value = await createOxPage();
});

async function onFile(e: Event) {
  const file = (e.target as HTMLInputElement).files?.[0];
  if (!file || !engine.value) return;
  doc.value?.dispose();
  doc.value = await engine.value.openFile(file);
  svg.value = doc.value.renderPageSvg(0);
}

onBeforeUnmount(() => {
  doc.value?.dispose();
  engine.value?.dispose();
});
</script>

<template>
  <ClientOnly>
    <input type="file" accept=".docx,.pptx,.xlsx,.csv" @change="onFile" />
    <div v-html="svg" />
  </ClientOnly>
</template>`,
              },
            ],
          },
          {
            id: "svelte-sveltekit",
            title: "Svelte 5 (Runes) & SvelteKit",
            paragraphs: [
              "In Svelte 5, initialize oxpage inside $effect (or guard with browser from $app/environment in SvelteKit) and return a cleanup function that disposes both OxPageHandle and OxPage.",
            ],
            codeTabs: [
              {
                label: "Svelte 5 (Runes)",
                code: `<script lang="ts">
  import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";

  let engine: OxPage | null = null;
  let doc: OxPageHandle | null = null;
  let svg = $state("");
  let page = $state(0);
  let pageCount = $state(0);

  $effect(() => {
    let active = true;
    createOxPage().then((instance) => {
      if (active) engine = instance;
      else instance.dispose();
    });
    return () => {
      active = false;
      doc?.dispose();
      engine?.dispose();
    };
  });

  async function onFile(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file || !engine) return;
    doc?.dispose();
    doc = await engine.openFile(file);
    page = 0;
    pageCount = doc.pageCount;
    svg = doc.renderPageSvg(0);
  }

  function goTo(next: number) {
    if (!doc) return;
    page = next;
    svg = doc.renderPageSvg(next);
  }

  function exportPdf() {
    if (!doc) return;
    const blob = new Blob([doc.exportPdf()], { type: "application/pdf" });
    const url = URL.createObjectURL(blob);
    Object.assign(document.createElement("a"), { href: url, download: "output.pdf" }).click();
    URL.revokeObjectURL(url);
  }
</script>

<input type="file" accept=".docx,.pptx,.xlsx,.csv,.wps,.doc,.xls,.ppt" onchange={onFile} />
{#if pageCount > 0}
  <div>
    <button disabled={page <= 0} onclick={() => goTo(page - 1)}>Prev</button>
    <span>{page + 1} / {pageCount}</span>
    <button disabled={page + 1 >= pageCount} onclick={() => goTo(page + 1)}>Next</button>
    <button onclick={exportPdf}>Export PDF</button>
  </div>
{/if}
<div>{@html svg}</div>`,
              },
              {
                label: "SvelteKit (SSR-Safe)",
                code: `<script lang="ts">
  import { browser } from "$app/environment";
  import type { OxPage, OxPageHandle } from "oxpage";

  let engine: OxPage | null = null;
  let doc: OxPageHandle | null = null;
  let svg = $state("");

  $effect(() => {
    if (!browser) return;
    let active = true;
    import("oxpage").then(async ({ createOxPage }) => {
      const instance = await createOxPage();
      if (active) engine = instance;
      else instance.dispose();
    });
    return () => {
      active = false;
      doc?.dispose();
      engine?.dispose();
    };
  });

  async function onFile(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file || !engine) return;
    doc?.dispose();
    doc = await engine.openFile(file);
    svg = doc.renderPageSvg(0);
  }
</script>

<input type="file" accept=".docx,.pptx,.xlsx,.csv" onchange={onFile} />
<div>{@html svg}</div>`,
              },
            ],
          },
          {
            id: "vanilla-fonts",
            title: "Vanilla TypeScript & Custom / Local OS Fonts",
            paragraphs: [
              "Because browser WASM cannot read OS fonts silently, pass open-source TTF/OTF font URLs to createOxPage({ fonts }) or let Chrome/Edge users opt in via window.queryLocalFonts() for 1:1 native desktop typography with zero server upload.",
            ],
            codeTabs: [
              {
                label: "Vanilla TS",
                code: `import { createOxPage } from "oxpage";

const engine = await createOxPage({
  // Optional: preload commercial-safe open-source fonts for CJK / Office metrics
  fonts: ["/fonts/Carlito-Regular.ttf", "/fonts/DroidSansFallbackFull.ttf"],
});

const input = document.querySelector<HTMLInputElement>("#file")!;
const stage = document.querySelector<HTMLDivElement>("#stage")!;
let currentDoc: Awaited<ReturnType<typeof engine.openFile>> | null = null;

input.addEventListener("change", async () => {
  const file = input.files?.[0];
  if (!file) return;
  currentDoc?.dispose();
  currentDoc = await engine.openFile(file);
  stage.innerHTML = currentDoc.renderPageSvg(0);
});`,
              },
              {
                label: "Local OS Font Sync (Chrome/Edge)",
                code: `// Optional: load user-approved OS fonts (e.g., Microsoft YaHei, SimSun, Calibri)
// 100% locally inside browser memory via the W3C Local Font Access API.
const queryLocalFonts = (window as unknown as {
  queryLocalFonts?: () => Promise<Array<{ family: string; blob: () => Promise<Blob> }>>;
}).queryLocalFonts;

if (queryLocalFonts) {
  const localFonts = await queryLocalFonts();
  for (const font of localFonts.filter((f) => /yahei|simsun|calibri|arial/i.test(f.family))) {
    await engine.loadFont(await font.blob());
  }
}`,
              },
            ],
          },
        ],
      },
      {
        slug: "cli-reference",
        group: "sdk",
        badge: "CLI",
        shortTitle: "CLI Reference",
        title: "oxpage Command-Line Tool",
        lead: "Standalone single-binary CLI for CI pipelines, batch conversions, metadata inspection, and reproducible benchmarking.",
        sections: [
          {
            id: "commands",
            title: "Commands & Flags",
            table: {
              headers: ["Command", "Description"],
              rows: [
                ["oxpage info <file>", "Print JSON metadata: document kind, page count, page pt sizes, and sheet names"],
                ["oxpage render <file> -o <out> --format png", "Render every page/slide to numbered PNGs (page_001.png, ...)"],
                ["oxpage render <file> -o <out> --format svg", "Render every page/slide to standalone SVG with embedded media"],
                ["oxpage render <file> -o out.pdf --format pdf", "Export a single pure-Rust vector PDF 1.7 document"],
              ],
            },
            codeTabs: [
              {
                label: "Examples",
                code: `cargo install oxpage-cli

oxpage info examples/samples/oxpage-benchmark-en.xlsx
oxpage render examples/samples/oxpage-launch-deck-en.pptx -o ./out --format png --dpi 150
oxpage render examples/samples/oxpage-whitepaper-en.docx -o ./out.pdf --format pdf`,
              },
            ],
          },
        ],
      },
      {
        slug: "architecture",
        group: "arch",
        badge: "18 Crates",
        shortTitle: "Architecture & Safety",
        title: "Workspace Architecture & Security Hardening",
        lead: "How oxpage achieves millisecond latency, #![forbid(unsafe_code)] memory safety, and zero-AGPL compliance across 18 focused crates.",
        sections: [
          {
            id: "crates",
            title: "Layered Crate Topology",
            table: {
              headers: ["Layer", "Crates", "Responsibility"],
              rows: [
                ["Facade & Apps", "oxpage, oxpage-cli, oxpage-wasm", "Ergonomic 3-line Rust API, CLI binary, and WebAssembly bindings"],
                ["Format Engines", "oxpage-docx, oxpage-pptx, oxpage-xlsx, oxpage-legacy, oxpage-chart, oxpage-math", "OOXML/OLE2/RTF/ODF parsing, 187 shapes, 12-family SmartArt, 160+ Excel 365 & financial/stat formulas, DependencyGraph incremental recalc, 3D/Bubble/Stock/Surface/ChartEx, OMML"],
                ["Typography & Layout", "oxpage-font, oxpage-shaping, oxpage-layout, oxpage-table, oxpage-pagination, oxpage-drawing", "fontdb + ttf-parser, rustybuzz + BiDi, CJK kinsoku, streaming first-page pagination"],
                ["IR & Render", "oxpage-model, oxpage-render", "Shared ScenePage IR, security fuses, SVG, tiny-skia PNG, PDF 1.7 (subsetter + /Outlines + external URI & #anchor GoTo links)"],
              ],
            },
          },
          {
            id: "hardening",
            title: "Built-In Security Guards",
            bullets: [
              "Workspace-wide #![forbid(unsafe_code)] and #![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)].",
              "Bounded ZIP decompression size & expansion-ratio guards against ZIP bombs.",
              "XML nesting depth limits, path traversal rejection, and canvas/grid OOM fuses in oxpage-model::limits.",
            ],
          },
        ],
      },
    ],
  },
  zh: {
    groups: [
      { id: "start", label: "快速上手" },
      { id: "sdk", label: "SDK 与命令行" },
      { id: "arch", label: "架构与安全" },
    ],
    pages: [
      {
        slug: "quick-start",
        group: "start",
        badge: "5 分钟上手",
        shortTitle: "快速上手",
        title: "快速上手",
        lead: "纯 Rust、零 AGPL Office 渲染引擎：无需 LibreOffice，服务端或浏览器 WASM 直接将 DOCX / PPTX / XLSX / CSV / WPS / 旧版 Office 输出为 SVG、PNG 与矢量 PDF。",
        sections: [
          {
            id: "why",
            title: "为什么选择 oxpage？",
            paragraphs: [
              "替代笨重的无头 LibreOffice（~600 MB、冷启动 ~1s）与 AGPL 套件：全仓纯 Rust（禁止 unsafe），MIT OR Apache-2.0 双协议，单二进制与浏览器 WASM 通用。",
            ],
            callout: {
              title: "单一场景树驱动全输出",
              body: "SVG、PNG（tiny-skia）与矢量 PDF 1.7（pdf-writer）共享同一 ScenePage IR，预览与导出排版严格一致。",
            },
          },
          {
            id: "rust-install",
            title: "Rust 3 行接入",
            paragraphs: ["从 crates.io 引入 oxpage v0.8.0（cargo add oxpage），支持自动字体加载与流式首屏逐页渲染："],
            codeTabs: [
              {
                label: "Rust",
                code: `// cargo add oxpage
let mut doc = oxpage::open("examples/samples/oxpage-whitepaper-zh.docx")?;
doc.export_pdf("whitepaper.pdf")?;
doc.export_pngs("./out", 150.0)?;`,
              },
              {
                label: "流式首屏渲染",
                code: `let engine = oxpage::Engine::new();
// 渐进式逐页回调：产出第 1 页即可立即返回，无需等待整本长文档排版完成
engine.stream_pages("report.docx", |page_idx, page| {
    let svg = oxpage::render_page_svg(&page);
    std::fs::write(format!("page_{page_idx}.svg"), svg)?;
    Ok(std::ops::ControlFlow::Continue(())) // 首屏模式可在 page_idx == 0 后 Break(())
})?;`,
              },
              {
                label: "批量复用字体引擎",
                code: `let mut engine = oxpage::Engine::new();
engine.load_font_dir("./fonts");

for path in ["report.docx", "deck.pptx", "model.xlsx"] {
    let mut doc = engine.open(path)?;
    doc.export_pdf(format!("{path}.pdf"))?;
}`,
              },
            ],
          },
          {
            id: "formats",
            title: "支持格式与核心能力",
            table: {
              headers: ["格式", "扩展名", "状态", "核心能力"],
              rows: [
                ["Word 文档", ".docx", "生产可用", "OpenType 塑形、CJK 禁则与方正公文字体映射、竖排表格/文本框、页眉斜排/图片水印、只读复选框（SDT/ffData）、流式首屏分页、跨页表、OMML 公式"],
                ["PPT 演示", ".pptx", "生产可用", "187 预设图形、渐变描边艺术字与单段特效、12 大类无缓存 SmartArt 自动布局、音视频封面标识、3D/气泡/股价/曲面与 ChartEx 图表、EMF/WMF/SVG"],
                ["Excel 表格", ".xlsx, .xlsm", "生产可用", "百万行 SoA 网格、160+ Excel 365 与金融/统计公式溢出、跨 Sheet 依赖图增量重算、结构化表格计算列自动填充、多级透视表与虚拟视口"],
                ["原生图表", "c: & cx:chartSpace", "三端共享", "经典图表 + 3D 透视挤出 + 气泡图/股价图/3D 曲面图 + ChartEx 6 类新图（瀑布/漏斗/树状/旭日/箱线/帕累托）、趋势线（公式/R²）与 X/Y 误差线"],
                ["文本数据", ".csv, .tsv", "生产可用", "chardetng 自动识别 UTF-8 / GBK 编码并流式装载"],
                ["加密文档", "OOXML + 旧版", "生产可用", "纯 Rust MS-OFFCRYPTO Standard / Agile AES（OOXML）与 MD5/SHA-1 RC4（.doc/.xls/.ppt）密码解密"],
                ["WPS 容器", ".wps, .et, .dps", "兼容支持", "自动识别 OOXML ZIP 封装或 OLE2 容器并路由"],
                ["旧版 Office", ".doc, .xls, .ppt", "兼容支持", "纯 Rust CFBF/OLE2 解码器：WW8（字体/PAPX/TAPX/SEPX/图片/OLE 公式图表）、BIFF8（样式/窗格/图片）、PPT97-2003（母版配色/图形/项目符号）"],
                ["RTF 与 ODF", ".rtf, .odt, .ods, .odp", "兼容支持", "纯 Rust RTF 1.5–1.9（样式/GBK/Unicode/表格/\\pict）与 OpenDocument 1.2/1.3 文档/表格/演示前端"],
              ],
            },
          },
        ],
      },
      {
        slug: "formats",
        group: "start",
        badge: "16 种输入 · 3 种输出",
        shortTitle: "支持格式清单",
        title: "支持格式清单",
        lead: "oxpage v0.8.0 输入容器、输出后端与能力边界一览。",
        sections: [
          {
            id: "input-matrix",
            title: "输入格式（16 种扩展名 + 加密文档）",
            table: {
              headers: ["类别", "扩展名", "状态", "核心能力"],
              rows: [
                ["Word", ".docx", "生产可用", "样式继承、rustybuzz 塑形、CJK 禁则与方正/公文字体映射、竖排单元格/文本框（tbRl/btLr/eaVert）、页眉文字/图片水印、只读复选框（SDT/ffData）、流式逐页渲染、跨页表、DrawingML/VML、OMML 公式"],
                ["PPT", ".pptx", "生产可用", "母版/版式继承、187 预设图形、渐变描边艺术字与单段文字特效、12 大类无缓存 SmartArt 自动布局、音视频封面帧占位标识、Linear-RGB、EMF/WMF/SVG"],
                ["Excel", ".xlsx, .xlsm", "生产可用", "百万行 SoA 网格、160+ Excel 365 与金融/统计公式（VSTACK、HSTACK、XLOOKUP、XNPV、XIRR、MIRR、CUMIPMT、PEARSON、NORM.S.INV）及溢出、跨 Sheet 依赖图增量重算、结构化表格计算列自动填充、ChartEx <cx:f> 实时水合、多级透视表、打印页眉页脚码与条件格式"],
                ["原生图表", "c: & cx:chartSpace", "三端共享", "柱 / 条 / 折线 / 面积 / 饼 / 散点 / 雷达 / 组合双轴 + 3D 透视挤出（bar3D、pie3D、area3D、line3D）+ 气泡图、股价图（OHLC/HLC）、3D 曲面图 + ChartEx（瀑布、漏斗、双层树状、旭日、箱线、帕累托）+ 趋势线（公式与 R²）与 X/Y 误差线"],
                ["CSV/TSV", ".csv, .tsv", "生产可用", "chardetng 自动识别 UTF-8 / GBK，直接进入表格排版"],
                ["加密文档", ".docx / .pptx / .xlsx / 旧版", "生产可用", "纯 Rust MS-OFFCRYPTO Standard / Agile AES 解密，以及 .doc/.xls/.ppt 的 MD5/CryptoAPI RC4 密码解密"],
                ["WPS", ".wps, .et, .dps", "兼容支持", "按魔数自动路由：新版 WPS OOXML 直走生产引擎，旧版 OLE2 走纯 Rust 二进制解码器"],
                ["旧版 Office", ".doc, .xls, .ppt", "兼容支持", "纯 Rust CFBF/OLE2 解码器：WW8（字体表、PAPX/TAPX、SEPX、页眉页脚、PICF 图片与 OLE MathType/图表）、BIFF8（调色板、冻结窗格、Escher 图片）、PPT97-2003（母版背景、配色、30+ 图形、项目符号）"],
                ["RTF 与 ODF", ".rtf, .odt, .ods, .odp", "兼容支持", "纯 Rust RTF 1.5–1.9（样式、GBK/Unicode、表格、\\pict 插图）与 OpenDocument 1.2/1.3 Writer/Calc/Impress 前端，直连统一 ScenePage 渲染管线"],
              ],
            },
          },
          {
            id: "output-matrix",
            title: "输出后端",
            table: {
              headers: ["输出", "后端", "场景"],
              rows: [
                ["SVG", "oxpage-render", "无损网页预览、缩略图、Excel 虚拟滚动视口与 PNG 透明划词文字层"],
                ["PNG", "tiny-skia (36–300 DPI)", "封面缩略图、视觉回归、高分逐页光栅化"],
                ["PDF 1.7", "pdf-writer + subsetter", "浏览器或服务端零依赖导出矢量 PDF：自动 TrueType 字体子集化（体积缩小 10×–20×），原生输出 /Outlines 书签目录树、可点击外链 URL 与文档内部 #anchor GoTo 跳转"],
              ],
            },
          },
          {
            id: "boundaries",
            title: "明确的非目标",
            bullets: [
              "不解析 PDF / OFD 输入（仅导出矢量 PDF 1.7）。",
              "不执行 VBA 宏（.xlsm 安全解析但不运行宏）。",
              "不含在线协同编辑（专注排版与渲染）。",
            ],
          },
        ],
      },
      {
        slug: "wasm-sdk",
        group: "sdk",
        badge: "oxpage",
        shortTitle: "浏览器 WASM SDK",
        title: "浏览器 WASM SDK（oxpage）",
        lead: "零后端 WebAssembly 内核（~2.3 MB gzip），浏览器内完成解析、SVG/PNG 预览与矢量 PDF 导出。",
        sections: [
          {
            id: "build",
            title: "构建与测试",
            codeTabs: [
              {
                label: "Shell",
                code: `pnpm --dir packages/wasm install
pnpm --dir packages/wasm build
pnpm --dir packages/wasm test`,
              },
            ],
          },
          {
            id: "api",
            title: "TypeScript 集成示例",
            paragraphs: [
              "推荐在应用生命周期内复用单个 OxPage 实例以共享已加载字体；切换文档时调用 doc.dispose() 及时释放 WebAssembly 堆内存。",
            ],
            codeTabs: [
              {
                label: "TypeScript",
                code: `import { createOxPage } from "oxpage";

const engine = await createOxPage({
  fonts: ["/fonts/NotoSansSC-Regular.ttf"], // 可选：按需加载开源中文字体
});

const doc = await engine.openFile(file);
console.log(doc.kind, doc.pageCount, doc.sheetNames);

// 1. 渲染内嵌图片的独立矢量 SVG
container.innerHTML = doc.renderPageSvg(0);

// 2. 渲染大表格虚拟滚动视口
const vpSvg = doc.renderSheetViewportSvg(0, { widthPt: 920, heightPt: 520 });

// 3. 导出 150 DPI PNG 或自动字体子集化纯 Rust 矢量 PDF 1.7
const png = doc.renderPagePng(0, 150);
const pdf = doc.exportPdf();

doc.dispose();`,
              },
              {
                label: "Web Worker 离屏防卡顿",
                code: `import { createOxPageWorker } from "oxpage";

// 在独立 Web Worker 线程完成解析、PNG 光栅化与 PDF 导出，保持主线程 60fps 流畅
const worker = await createOxPageWorker({
  fonts: ["/fonts/NotoSansSC-Regular.ttf"],
});
const doc = await worker.openFile(file);
container.innerHTML = await doc.renderPageSvg(0);
const pdf = await doc.exportPdf();
await doc.dispose();`,
              },
            ],
            callout: {
              title: "WASM vs. 服务端",
              body: "零后端 WASM 适合注重隐私与零成本静态部署；防下载水印、全端 1:1 字体、共享缓存或 50 MB+ 大文件建议部署原生 Rust 服务端。",
            },
          },
          {
            id: "wasm-limitations",
            title: "纯前端 WASM 边界",
            table: {
              headers: ["维度", "浏览器限制", "服务端优势"],
              rows: [
                ["字体", "仅桌面 Chrome/Edge 可授权同步系统字体；手机/微信/Safari/Firefox 仅用内置开源字体。", "全端开箱 1:1 原厂字体。"],
                ["内存", "32 位单线程 WASM（~2.3 MB gzip），> 30–50 MB 文件在移动端易卡顿。", "≤ 200 MB 稳定渲染 50–500 MB 文档。"],
                ["安全", "原文件字节会下发至浏览器内存（DevTools 可另存）。", "防下载、动态水印与审计。"],
                ["缓存", "多人查看同一文件会各自重复下载与解析。", "解析一次，千人毫秒级复用。"],
                ["范围", "仅静态 Office / WPS 预览。", "PDF/OFD/CAD、PPTX 动画与 Univer 编辑。"],
              ],
            },
          },
        ],
      },
      {
        slug: "frameworks",
        group: "sdk",
        badge: "React · Vue · Svelte",
        shortTitle: "框架集成指南",
        title: "框架集成指南",
        lead: "React 19、Next.js、Vue 3、Nuxt 3、Svelte 5、SvelteKit 与原生 TS 开箱示例。",
        sections: [
          {
            id: "bundler-setup",
            title: "安装与 Vite 配置",
            paragraphs: [
              "Vite 项目需将 oxpage 加入 optimizeDeps.exclude，避免预打包破坏同目录 .wasm 路径。",
            ],
            codeTabs: [
              {
                label: "安装",
                code: `npm install oxpage
# 或
pnpm add oxpage`,
              },
              {
                label: "vite.config.ts",
                code: `import { defineConfig } from "vite";

export default defineConfig({
  optimizeDeps: {
    // 关键配置：避免 Vite 预打包破坏 oxpage_wasm_bg.wasm 相对路径
    exclude: ["oxpage"],
  },
  build: {
    target: "es2022",
  },
});`,
              },
            ],
            callout: {
              title: "最佳实践：单引擎复用 + 及时释放 doc.dispose()",
              body: "建议整个页面/会话只创建一个 OxPage 实例以复用已加载字体；切换文档或组件卸载时务必调用 doc.dispose()，立即归还 WebAssembly 堆内存。",
            },
          },
          {
            id: "react-nextjs",
            title: "React 19 与 Next.js（App Router）",
            paragraphs: [
              "在 React SPA（Vite）中配合取消标志位初始化 createOxPage()，可安全兼容 React StrictMode 双重挂载；在 Next.js App Router 中需声明 \"use client\" 并在 useEffect 内动态 import(\"oxpage\")，避免服务端渲染阶段加载 WASM。",
            ],
            codeTabs: [
              {
                label: "React 19 (Vite)",
                code: `import { useEffect, useRef, useState } from "react";
import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";

export function OfficeViewer() {
  const engineRef = useRef<OxPage | null>(null);
  const docRef = useRef<OxPageHandle | null>(null);
  const [svg, setSvg] = useState("");
  const [page, setPage] = useState(0);
  const [pageCount, setPageCount] = useState(0);

  useEffect(() => {
    let active = true;
    createOxPage().then((engine) => {
      if (active) engineRef.current = engine;
      else engine.dispose();
    });
    return () => {
      active = false;
      docRef.current?.dispose();
      engineRef.current?.dispose();
    };
  }, []);

  const handleFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file || !engineRef.current) return;
    docRef.current?.dispose();
    const doc = await engineRef.current.openFile(file);
    docRef.current = doc;
    setPage(0);
    setPageCount(doc.pageCount);
    setSvg(doc.renderPageSvg(0));
  };

  const goTo = (next: number) => {
    if (!docRef.current) return;
    setPage(next);
    setSvg(docRef.current.renderPageSvg(next));
  };

  const downloadPdf = () => {
    if (!docRef.current) return;
    const blob = new Blob([docRef.current.exportPdf()], { type: "application/pdf" });
    const url = URL.createObjectURL(blob);
    Object.assign(document.createElement("a"), { href: url, download: "output.pdf" }).click();
    URL.revokeObjectURL(url);
  };

  return (
    <div>
      <input type="file" accept=".docx,.pptx,.xlsx,.csv,.wps,.doc,.xls,.ppt" onChange={handleFile} />
      {pageCount > 0 && (
        <div>
          <button disabled={page <= 0} onClick={() => goTo(page - 1)}>上一页</button>
          <span>{page + 1} / {pageCount}</span>
          <button disabled={page + 1 >= pageCount} onClick={() => goTo(page + 1)}>下一页</button>
          <button onClick={downloadPdf}>导出矢量 PDF</button>
        </div>
      )}
      <div dangerouslySetInnerHTML={{ __html: svg }} />
    </div>
  );
}`,
              },
              {
                label: "Next.js (App Router)",
                code: `"use client";

import { useEffect, useRef, useState } from "react";
import type { OxPage, OxPageHandle } from "oxpage";

export default function NextOfficeViewer() {
  const engineRef = useRef<OxPage | null>(null);
  const docRef = useRef<OxPageHandle | null>(null);
  const [svg, setSvg] = useState("");

  useEffect(() => {
    let active = true;
    // 动态导入确保 WASM 仅在浏览器端加载，跳过 SSR
    import("oxpage").then(async ({ createOxPage }) => {
      const engine = await createOxPage();
      if (active) engineRef.current = engine;
      else engine.dispose();
    });
    return () => {
      active = false;
      docRef.current?.dispose();
      engineRef.current?.dispose();
    };
  }, []);

  const onFile = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file || !engineRef.current) return;
    docRef.current?.dispose();
    docRef.current = await engineRef.current.openFile(file);
    setSvg(docRef.current.renderPageSvg(0));
  };

  return (
    <section>
      <input type="file" accept=".docx,.pptx,.xlsx,.csv" onChange={onFile} />
      <div dangerouslySetInnerHTML={{ __html: svg }} />
    </section>
  );
}`,
              },
            ],
          },
          {
            id: "vue-nuxt",
            title: "Vue 3（<script setup>）与 Nuxt 3",
            paragraphs: [
              "请使用 shallowRef 保存 OxPage 与 OxPageHandle 实例（不要使用 ref/reactive），避免 Vue Proxy 代理破坏底层 WASM 类的私有字段；并在 onBeforeUnmount 中释放句柄。",
            ],
            codeTabs: [
              {
                label: "Vue 3 (<script setup>)",
                code: `<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";

const engine = shallowRef<OxPage | null>(null);
const doc = shallowRef<OxPageHandle | null>(null);
const svg = ref("");
const page = ref(0);
const pageCount = ref(0);

onMounted(async () => {
  engine.value = await createOxPage();
});

async function onFileChange(event: Event) {
  const file = (event.target as HTMLInputElement).files?.[0];
  if (!file || !engine.value) return;
  doc.value?.dispose();
  const handle = await engine.value.openFile(file);
  doc.value = handle;
  page.value = 0;
  pageCount.value = handle.pageCount;
  svg.value = handle.renderPageSvg(0);
}

function goTo(next: number) {
  if (!doc.value) return;
  page.value = next;
  svg.value = doc.value.renderPageSvg(next);
}

function exportPdf() {
  if (!doc.value) return;
  const blob = new Blob([doc.value.exportPdf()], { type: "application/pdf" });
  const url = URL.createObjectURL(blob);
  Object.assign(document.createElement("a"), { href: url, download: "output.pdf" }).click();
  URL.revokeObjectURL(url);
}

onBeforeUnmount(() => {
  doc.value?.dispose();
  engine.value?.dispose();
});
</script>

<template>
  <div>
    <input type="file" accept=".docx,.pptx,.xlsx,.csv,.wps,.doc,.xls,.ppt" @change="onFileChange" />
    <div v-if="pageCount > 0">
      <button :disabled="page <= 0" @click="goTo(page - 1)">上一页</button>
      <span>{{ page + 1 }} / {{ pageCount }}</span>
      <button :disabled="page + 1 >= pageCount" @click="goTo(page + 1)">下一页</button>
      <button @click="exportPdf">导出矢量 PDF</button>
    </div>
    <div v-html="svg" />
  </div>
</template>`,
              },
              {
                label: "Nuxt 3",
                code: `<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import type { OxPage, OxPageHandle } from "oxpage";

const engine = shallowRef<OxPage | null>(null);
const doc = shallowRef<OxPageHandle | null>(null);
const svg = ref("");

onMounted(async () => {
  // 仅在客户端挂载后动态加载 WASM
  const { createOxPage } = await import("oxpage");
  engine.value = await createOxPage();
});

async function onFile(e: Event) {
  const file = (e.target as HTMLInputElement).files?.[0];
  if (!file || !engine.value) return;
  doc.value?.dispose();
  doc.value = await engine.value.openFile(file);
  svg.value = doc.value.renderPageSvg(0);
}

onBeforeUnmount(() => {
  doc.value?.dispose();
  engine.value?.dispose();
});
</script>

<template>
  <ClientOnly>
    <input type="file" accept=".docx,.pptx,.xlsx,.csv" @change="onFile" />
    <div v-html="svg" />
  </ClientOnly>
</template>`,
              },
            ],
          },
          {
            id: "svelte-sveltekit",
            title: "Svelte 5（Runes）与 SvelteKit",
            paragraphs: [
              "在 Svelte 5 中通过 $effect 初始化引擎并在清理函数中释放内存；在 SvelteKit 中结合 $app/environment 的 browser 标志跳过服务端执行。",
            ],
            codeTabs: [
              {
                label: "Svelte 5 (Runes)",
                code: `<script lang="ts">
  import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";

  let engine: OxPage | null = null;
  let doc: OxPageHandle | null = null;
  let svg = $state("");
  let page = $state(0);
  let pageCount = $state(0);

  $effect(() => {
    let active = true;
    createOxPage().then((instance) => {
      if (active) engine = instance;
      else instance.dispose();
    });
    return () => {
      active = false;
      doc?.dispose();
      engine?.dispose();
    };
  });

  async function onFile(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file || !engine) return;
    doc?.dispose();
    doc = await engine.openFile(file);
    page = 0;
    pageCount = doc.pageCount;
    svg = doc.renderPageSvg(0);
  }

  function goTo(next: number) {
    if (!doc) return;
    page = next;
    svg = doc.renderPageSvg(next);
  }

  function exportPdf() {
    if (!doc) return;
    const blob = new Blob([doc.exportPdf()], { type: "application/pdf" });
    const url = URL.createObjectURL(blob);
    Object.assign(document.createElement("a"), { href: url, download: "output.pdf" }).click();
    URL.revokeObjectURL(url);
  }
</script>

<input type="file" accept=".docx,.pptx,.xlsx,.csv,.wps,.doc,.xls,.ppt" onchange={onFile} />
{#if pageCount > 0}
  <div>
    <button disabled={page <= 0} onclick={() => goTo(page - 1)}>上一页</button>
    <span>{page + 1} / {pageCount}</span>
    <button disabled={page + 1 >= pageCount} onclick={() => goTo(page + 1)}>下一页</button>
    <button onclick={exportPdf}>导出矢量 PDF</button>
  </div>
{/if}
<div>{@html svg}</div>`,
              },
              {
                label: "SvelteKit (SSR 安全)",
                code: `<script lang="ts">
  import { browser } from "$app/environment";
  import type { OxPage, OxPageHandle } from "oxpage";

  let engine: OxPage | null = null;
  let doc: OxPageHandle | null = null;
  let svg = $state("");

  $effect(() => {
    if (!browser) return;
    let active = true;
    import("oxpage").then(async ({ createOxPage }) => {
      const instance = await createOxPage();
      if (active) engine = instance;
      else instance.dispose();
    });
    return () => {
      active = false;
      doc?.dispose();
      engine?.dispose();
    };
  });

  async function onFile(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file || !engine) return;
    doc?.dispose();
    doc = await engine.openFile(file);
    svg = doc.renderPageSvg(0);
  }
</script>

<input type="file" accept=".docx,.pptx,.xlsx,.csv" onchange={onFile} />
<div>{@html svg}</div>`,
              },
            ],
          },
          {
            id: "vanilla-fonts",
            title: "原生 TypeScript 与字体加载（含本机字体同步）",
            paragraphs: [
              "由于浏览器沙箱禁止静默读取系统字体，推荐通过 createOxPage({ fonts }) 预加载开源商用安全字体；在 Chrome / Edge 中还可接入 W3C Local Font Access API，让用户授权将本机微软雅黑、宋体等直接喂给本地 WASM 内存（零上传）。",
            ],
            codeTabs: [
              {
                label: "Vanilla TS",
                code: `import { createOxPage } from "oxpage";

const engine = await createOxPage({
  // 可选：预加载开源中英字体，确保离线中文排版与矢量 PDF 导出清晰完整
  fonts: ["/fonts/Carlito-Regular.ttf", "/fonts/DroidSansFallbackFull.ttf"],
});

const input = document.querySelector<HTMLInputElement>("#file")!;
const stage = document.querySelector<HTMLDivElement>("#stage")!;
let currentDoc: Awaited<ReturnType<typeof engine.openFile>> | null = null;

input.addEventListener("change", async () => {
  const file = input.files?.[0];
  if (!file) return;
  currentDoc?.dispose();
  currentDoc = await engine.openFile(file);
  stage.innerHTML = currentDoc.renderPageSvg(0);
});`,
              },
              {
                label: "同步本机系统字体 (Chrome/Edge)",
                code: `// 可选：通过 W3C Local Font Access API 本地加载系统自带微软雅黑/宋体/Calibri（全程零上传）
const queryLocalFonts = (window as unknown as {
  queryLocalFonts?: () => Promise<Array<{ family: string; blob: () => Promise<Blob> }>>;
}).queryLocalFonts;

if (queryLocalFonts) {
  const localFonts = await queryLocalFonts();
  for (const font of localFonts.filter((f) => /yahei|simsun|calibri|arial/i.test(f.family))) {
    await engine.loadFont(await font.blob());
  }
}`,
              },
            ],
          },
        ],
      },
      {
        slug: "cli-reference",
        group: "sdk",
        badge: "CLI",
        shortTitle: "命令行参考",
        title: "oxpage 命令行工具参考",
        lead: "单二进制命令行工具，适用于 CI 自动化转换、文档元信息探查与可复现性能基准测试。",
        sections: [
          {
            id: "commands",
            title: "常用子命令",
            table: {
              headers: ["命令", "说明"],
              rows: [
                ["oxpage info <file>", "输出 JSON 元信息：文档类型、总页数、物理尺寸（pt）与工作表名称"],
                ["oxpage render <file> -o <out> --format png", "逐页输出高清 PNG（page_001.png ...）"],
                ["oxpage render <file> -o <out> --format svg", "逐页输出内嵌媒体的矢量 SVG"],
                ["oxpage render <file> -o out.pdf --format pdf", "导出纯 Rust 矢量 PDF 1.7 文档"],
              ],
            },
            codeTabs: [
              {
                label: "命令示例",
                code: `cargo install oxpage-cli

oxpage info examples/samples/oxpage-benchmark-zh.xlsx
oxpage render examples/samples/oxpage-launch-deck-zh.pptx -o ./out --format png --dpi 150
oxpage render examples/samples/oxpage-whitepaper-zh.docx -o ./out.pdf --format pdf`,
              },
            ],
          },
        ],
      },
      {
        slug: "architecture",
        group: "arch",
        badge: "18 Crates",
        shortTitle: "架构与安全",
        title: "工作区架构与抗畸形安全防线",
        lead: "解析 oxpage 如何通过 18 个纯 Rust crate 实现毫秒级冷启动、内存安全与零 AGPL 合规。",
        sections: [
          {
            id: "crates",
            title: "分层 Crate 结构",
            table: {
              headers: ["层级", "核心 Crate", "职责"],
              rows: [
                ["门面与应用", "oxpage, oxpage-cli, oxpage-wasm", "3 行 Rust 极简门面、独立命令行与 WebAssembly 绑定"],
                ["格式引擎", "oxpage-docx, oxpage-pptx, oxpage-xlsx, oxpage-legacy, oxpage-chart, oxpage-math", "OOXML/OLE2/RTF/ODF 解析、187 预设图形、12 类 SmartArt、160+ Excel 365 与金融/统计公式、跨 Sheet 依赖图增量重算、3D/气泡/股价/曲面/ChartEx、OMML 数学"],
                ["字体与排版", "oxpage-font, oxpage-shaping, oxpage-layout, oxpage-table, oxpage-pagination, oxpage-drawing", "fontdb + ttf-parser、rustybuzz + BiDi、CJK 禁则、流式首屏逐页排版"],
                ["统一 IR 与渲染", "oxpage-model, oxpage-render", "ScenePage 场景树、安全熔断、SVG、tiny-skia PNG 与 PDF 1.7（字体子集化 + /Outlines 书签 + 外链与 #anchor 内链跳转）"],
              ],
            },
          },
          {
            id: "hardening",
            title: "内置安全熔断机制",
            bullets: [
              "全仓强制 #![forbid(unsafe_code)]，非测试代码严禁 .unwrap() / .expect() / panic!()。",
              "内置 ZIP 炸弹解压大小与膨胀比熔断器，拒绝恶意压缩包耗尽内存。",
              "内置 XML 嵌套深度限制、路径穿越拦截与超大画布 OOM 熔断（oxpage-model::limits）。",
            ],
          },
        ],
      },
    ],
  },
};
