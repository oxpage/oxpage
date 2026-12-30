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
        title: "Quick Start with oxpage",
        lead: "Render DOCX, PPTX, XLSX, CSV, and legacy Office files to SVG, PNG, and vector PDF in pure Rust or 100% client-side WebAssembly — no LibreOffice or AGPL dependencies.",
        sections: [
          {
            id: "why",
            title: "Why oxpage?",
            paragraphs: [
              "Traditional server-side Office preview pipelines wrap LibreOffice headless (~600 MB external C++ suite, ~1s process startup) or AGPL-licensed web suites. oxpage replaces the entire stack with a memory-safe, #![forbid(unsafe_code)] Rust workspace dual-licensed under MIT OR Apache-2.0.",
            ],
            callout: {
              title: "Single Layout Tree Across Outputs",
              body: "SVG previews, tiny-skia PNG rasters, and pdf-writer vector PDFs all consume the exact same ScenePage IR — guaranteeing identical line breaks, charts, and pagination everywhere.",
            },
          },
          {
            id: "rust-install",
            title: "Use from Rust (3 Lines)",
            paragraphs: [
              "Add the top-level oxpage facade crate and render any supported file format with automatic font discovery via SharedFontManager:",
            ],
            codeTabs: [
              {
                label: "Rust",
                code: `let mut doc = oxpage::open("examples/samples/oxpage-whitepaper-en.docx")?;
doc.export_pdf("whitepaper.pdf")?;
doc.export_pngs("./out", 150.0)?;`,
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
                ["Word", ".docx", "Production", "OpenType shaping, CJK kinsoku, tables, DrawingML/VML, OMML math, dynamic fields"],
                ["Slides", ".pptx", "Production", "187 ECMA-376 preset shapes, linear-RGB colors, effects, EMF/WMF/SVG, charts"],
                ["Sheets", ".xlsx, .xlsm", "Production", "1M-row columnar SoA grid, 120+ formulas, numFmts, data bars, charts, print/viewport"],
                ["Data", ".csv, .tsv", "Production", "Automatic UTF-8 / GBK detection via chardetng"],
                ["Encrypted", "OOXML AES", "Production", "MS-OFFCRYPTO Standard & Agile password decryption"],
                ["WPS", ".wps, .et, .dps", "Preview", "Automatic OOXML ZIP / OLE2 container routing"],
                ["Legacy", ".doc, .xls, .ppt", "Preview", "Pure-Rust CFBF/OLE2 binary decoders (WW8 / BIFF8 / PPT97-2003)"],
              ],
            },
          },
        ],
      },
      {
        slug: "formats",
        group: "start",
        badge: "12 Input · 3 Output",
        shortTitle: "Supported Formats",
        title: "Supported Formats & Capability Matrix",
        lead: "Complete breakdown of every input document container, rendering backend, and explicit capability boundary supported by oxpage.",
        sections: [
          {
            id: "input-matrix",
            title: "Input Formats (12 Extensions + Encrypted OOXML)",
            table: {
              headers: ["Category", "Extensions", "Status", "Key Capabilities"],
              rows: [
                ["WordprocessingML", ".docx", "Production", "Styles inheritance, rustybuzz shaping, CJK kinsoku, BiDi, headers/footers, footnotes/endnotes, cross-page tables, DrawingML/VML, OMML math, dynamic fields"],
                ["PresentationML", ".pptx", "Production", "Master/Layout/Slide inheritance, all 187 ECMA-376 preset shapes, linear-RGB tint/shade, gradients/patterns, tableStyles.xml, normAutofit, effects, EMF/WMF/SVG"],
                ["SpreadsheetML", ".xlsx, .xlsm", "Production", "1M-row SoA grid, 120+ formulas + dynamic spill, accounting/date/CJK numFmts, data bars/color scales/icons, PivotTable caches, print pagination & virtual viewport"],
                ["Delimited Text", ".csv, .tsv", "Production", "Automatic UTF-8 / GBK encoding detection via chardetng streamed directly into the spreadsheet layout engine"],
                ["Encrypted OOXML", ".docx / .pptx / .xlsx", "Production", "Pure-Rust MS-OFFCRYPTO Standard & Agile AES/SHA decryption via password option"],
                ["WPS Containers", ".wps, .et, .dps", "Preview", "Magic-byte detection routing ZIP-packaged OOXML or OLE2/CFBF payloads into the matching layout engine"],
                ["Legacy Binary Office", ".doc, .xls, .ppt", "Preview", "Pure-Rust CFBF/OLE2 container parser covering WW8, BIFF8, and PPT97-2003 streams"],
              ],
            },
          },
          {
            id: "output-matrix",
            title: "Unified Output Backends",
            paragraphs: [
              "All output backends consume the exact same LayoutPage / ScenePage intermediate representation, ensuring identical line wraps, chart scales, and page counts across preview and export.",
            ],
            table: {
              headers: ["Output", "Backend", "Use Cases"],
              rows: [
                ["SVG", "oxpage-render (SVG)", "Zero-blur web preview with embedded media, scalable thumbnails, and sub-ms spreadsheet virtual viewport"],
                ["PNG", "tiny-skia (36–300 DPI)", "Server-side thumbnailing, visual regression testing, and high-DPI page rasterization"],
                ["Vector PDF 1.7", "pdf-writer", "Client-side or server-side printable vector PDF export with zero external browser or LibreOffice"],
              ],
            },
          },
          {
            id: "boundaries",
            title: "Explicit Non-Goals / Not Supported",
            bullets: [
              "PDF / OFD input parsing: oxpage exports vector PDF 1.7, and does not parse PDF/OFD files as input.",
              "VBA macro execution: .xlsm workbooks are parsed and rendered safely without executing macros.",
              "Real-time collaborative editing: oxpage focuses strictly on high-fidelity parsing, layout, rendering, and conversion.",
            ],
          },
        ],
      },
      {
        slug: "wasm-sdk",
        group: "sdk",
        badge: "oxpage",
        shortTitle: "Browser WASM SDK",
        title: "Zero-Backend Browser SDK (oxpage)",
        lead: "Parse, calculate live spreadsheet formulas, render crisp SVG/PNG pages, and export pure-Rust vector PDF entirely inside the browser WebAssembly sandbox.",
        sections: [
          {
            id: "build",
            title: "Build & Test Locally",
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

// 3. PNG raster (150 DPI) or vector PDF 1.7
const png = doc.renderPagePng(0, 150);
const pdf = doc.exportPdf();

doc.dispose();`,
              },
            ],
            callout: {
              title: "When to Add a Backend?",
              body: "Pure WASM is ideal for offline viewers, privacy-first apps, and zero-cost static hosting. For DRM anti-download protection, server-side pixel watermarks, 1:1 OS fonts on mobile/Safari/Firefox, shared caching, or 50 MB+ documents, deploy the native Rust oxpage binary on your backend.",
            },
          },
          {
            id: "wasm-limitations",
            title: "Known Limitations of Pure Client-Side WebAssembly",
            paragraphs: [
              "Pure client-side rendering has inherent browser sandbox trade-offs that every engineering team should evaluate before choosing WASM-only vs. server-side native Rust:",
            ],
            table: {
              headers: ["Limitation", "Why It Happens in Browsers", "When to Switch to Native Rust Server"],
              rows: [
                ["Font Sandbox & Mobile Limits", "Browsers block silent OS font reads. Only desktop Chrome/Edge support opt-in Local Font Access API; iOS/Android/WeChat/Safari/Firefox only see bundled open-source fonts.", "Need 1:1 Microsoft YaHei / SimSun / corporate font fidelity on every phone & browser out of the box."],
                ["32-Bit Memory & Bundle Size", "Single-threaded 32-bit WASM linear memory (~2.3 MB gzipped + fonts). Files > 30–50 MB or media-heavy decks can lag or OOM on mobile devices.", "Need to render 50–500 MB documents or high-DPI multi-page decks reliably on low-RAM mobile clients."],
                ["No Anti-Download / DRM", "Raw .docx/.pptx/.xlsx bytes must be downloaded into browser memory; anyone can save the source file from DevTools Network.", "Need anti-download protection, server-baked dynamic watermarks, RBAC, or audit logs."],
                ["No Shared Cache", "1,000 viewers reading the same document download and parse it 1,000 times independently.", "High-concurrency viewing where parsing once and serving cached pages in milliseconds matters."],
                ["Format & Interaction Scope", "Pure WASM covers static Office/WPS preview without native C++ PDFium, OFD, CAD, full PPTX animation playback, or collaborative editing.", "Need PDF/OFD/CAD preview, PPTX animations, or Univer collaborative editing in one stack."],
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
        title: "Framework Integration Guides",
        lead: "Copy-paste recipes for integrating oxpage WebAssembly into React 19, Next.js, Vue 3, Nuxt 3, Svelte 5, SvelteKit, and Vanilla TypeScript — including Vite/WASM bundler config and clean memory disposal.",
        sections: [
          {
            id: "bundler-setup",
            title: "Install & Bundler Setup (Vite / SSR)",
            paragraphs: [
              "Install the top-level oxpage npm package (~2.3 MB gzipped WASM). If you use Vite (React, Vue, Svelte, Nuxt, SvelteKit), add oxpage to optimizeDeps.exclude so Vite serves the adjacent .wasm binary directly instead of pre-bundling it with esbuild.",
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
                code: `cargo build --release -p oxpage-cli

./target/release/oxpage info examples/samples/oxpage-benchmark-en.xlsx
./target/release/oxpage render examples/samples/oxpage-launch-deck-en.pptx -o ./out --format png --dpi 150
./target/release/oxpage render examples/samples/oxpage-whitepaper-en.docx -o ./out.pdf --format pdf`,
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
                ["Format Engines", "oxpage-docx, oxpage-pptx, oxpage-xlsx, oxpage-legacy, oxpage-chart, oxpage-math", "OOXML/OLE2 parsing, 187 preset shapes, 120+ formulas, shared charts, OMML"],
                ["Typography & Layout", "oxpage-font, oxpage-shaping, oxpage-layout, oxpage-table, oxpage-pagination, oxpage-drawing", "fontdb + ttf-parser, rustybuzz + BiDi, CJK kinsoku, cross-page pagination"],
                ["IR & Render", "oxpage-model, oxpage-render", "Shared ScenePage IR, security fuses, SVG, tiny-skia PNG, pdf-writer PDF"],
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
        title: "oxpage 快速上手指南",
        lead: "纯 Rust、零 AGPL 跨平台 Office 文档排版渲染引擎：无需 LibreOffice 或无头浏览器，在服务端或浏览器 WebAssembly 直接将 DOCX / PPTX / XLSX / CSV / 旧版 Office 渲染为 SVG、PNG 与矢量 PDF。",
        sections: [
          {
            id: "why",
            title: "为什么选择 oxpage？",
            paragraphs: [
              "传统的文档预览方案往往依赖笨重的 LibreOffice 无头进程（约 600 MB 外部套件、冷启动约 1 秒）或带强传染协议的 AGPL 套件。oxpage 采用全栈纯 Rust 实现（禁止 unsafe），采用 MIT OR Apache-2.0 双协议，单二进制与浏览器 WASM 双端通吃。",
            ],
            callout: {
              title: "同一布局树驱动所有输出后端",
              body: "SVG 在线预览、tiny-skia PNG 栅格图与 pdf-writer 矢量 PDF 共享完全相同的 ScenePage 矢量场景树，彻底消除预览与导出 PDF 页码错位问题。",
            },
          },
          {
            id: "rust-install",
            title: "Rust 后端 3 行接入",
            paragraphs: [
              "引入顶层门面 crate oxpage，内部自动通过 SharedFontManager 复用系统或企业自定义字体库：",
            ],
            codeTabs: [
              {
                label: "Rust",
                code: `let mut doc = oxpage::open("examples/samples/oxpage-whitepaper-zh.docx")?;
doc.export_pdf("whitepaper.pdf")?;
doc.export_pngs("./out", 150.0)?;`,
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
                ["Word 文档", ".docx", "生产可用", "OpenType 塑形、中日韩禁则、跨页表、DrawingML/VML、OMML 数学公式、动态域"],
                ["PPT 演示", ".pptx", "生产可用", "全量 187 种 ECMA-376 预设图形、Linear-RGB、特效滤镜、EMF/WMF/SVG、图表"],
                ["Excel 表格", ".xlsx, .xlsm", "生产可用", "百万行列式 SoA 网格、120+ 实时公式、数字格式、条件格式数据条、原生图表"],
                ["文本数据", ".csv, .tsv", "生产可用", "chardetng 自动识别 UTF-8 / GBK 编码并流式装载"],
                ["加密文档", "OOXML 加密", "生产可用", "纯 Rust MS-OFFCRYPTO Standard / Agile 密码解密"],
                ["WPS 容器", ".wps, .et, .dps", "预览兼容", "自动识别 OOXML ZIP 封装或 OLE2 容器并路由"],
                ["旧版 Office", ".doc, .xls, .ppt", "预览兼容", "纯 Rust CFBF/OLE2 二进制解码器（WW8 / BIFF8 / PPT97-2003）"],
              ],
            },
          },
        ],
      },
      {
        slug: "formats",
        group: "start",
        badge: "12 种输入 · 3 种输出",
        shortTitle: "支持格式清单",
        title: "支持格式与能力边界说明",
        lead: "完整列出 oxpage 引擎支持的所有输入文档格式、统一输出后端以及明确的边界说明，方便技术选型评估。",
        sections: [
          {
            id: "input-matrix",
            title: "支持的输入格式（12 种扩展名 + 加密 OOXML）",
            table: {
              headers: ["格式类别", "扩展名", "支持级别", "核心能力"],
              rows: [
                ["Word 文档", ".docx", "生产可用", "完整样式继承、rustybuzz 塑形、中日韩禁则、BiDi、页眉页脚、脚注尾注、跨页嵌套表、DrawingML/VML、OMML 数学公式与动态域"],
                ["PPT 演示文稿", ".pptx", "生产可用", "母版/版式/幻灯片继承、全量 187 种预设图形、Linear-RGB 色彩管线、渐变与图案、tableStyles、normAutofit、特效滤镜与 EMF/WMF/SVG"],
                ["Excel 电子表格", ".xlsx, .xlsm", "生产可用", "百万行列式 SoA 网格、120+ 实时公式与动态溢出、会计/日期/中文大写格式、数据条/色阶/图标集、透视表缓存、打印分页与虚拟视口"],
                ["纯文本数据表", ".csv, .tsv", "生产可用", "通过 chardetng 自动识别 UTF-8 / GBK 编码并流式装入列式表格布局引擎"],
                ["密码加密 OOXML", ".docx / .pptx / .xlsx", "生产可用", "内置纯 Rust MS-OFFCRYPTO Standard / Agile AES 加密解密（支持传入密码打开）"],
                ["WPS 容器格式", ".wps, .et, .dps", "预览兼容", "自动按文件魔数识别 OOXML ZIP 封装或 OLE2/CFBF 容器并路由至对应内核"],
                ["旧版二进制 Office", ".doc, .xls, .ppt", "预览兼容", "纯 Rust CFBF/OLE2 二进制解析器，覆盖 WW8、BIFF8 与 PPT97-2003"],
              ],
            },
          },
          {
            id: "output-matrix",
            title: "统一输出后端",
            paragraphs: [
              "所有输出后端均消费同一套 LayoutPage / ScenePage 矢量场景树，彻底保证在线 SVG 预览、PNG 截图与导出 PDF 的断行、图表刻度与页码严格一致。",
            ],
            table: {
              headers: ["输出格式", "底层实现", "典型场景"],
              rows: [
                ["矢量 SVG", "oxpage-render (SVG)", "无损高清网页预览（自动内嵌图片）、缩略图栏、亚毫秒级 Excel 虚拟滚动视口"],
                ["高清 PNG", "tiny-skia (36–300 DPI)", "服务端封面缩略图、视觉回归评测与高分辨率逐页光栅化"],
                ["矢量 PDF 1.7", "pdf-writer", "浏览器端或服务端零依赖导出可打印矢量 PDF，无需 LibreOffice 或无头浏览器"],
              ],
            },
          },
          {
            id: "boundaries",
            title: "明确的能力边界（不支持项）",
            bullets: [
              "不支持 PDF / OFD 作为输入解析：oxpage 支持导出矢量 PDF 1.7，但不负责解析 PDF 或 OFD 文档。",
              "不执行 VBA 宏：支持安全解析与渲染 .xlsm 工作簿的表格和公式，但不会执行其中的 VBA 宏代码。",
              "不含在线协同编辑：oxpage 专注高保真文档解析、排版、预览渲染与格式导出。",
            ],
          },
        ],
      },
      {
        slug: "wasm-sdk",
        group: "sdk",
        badge: "oxpage",
        shortTitle: "浏览器 WASM SDK",
        title: "零后端浏览器离线 SDK（oxpage）",
        lead: "将整套纯 Rust 排版渲染内核编译为 WebAssembly（约 2.5 MB gzip），文件永不上传服务器，直接在浏览器内完成解析、公式求值、SVG 预览、PNG 与矢量 PDF 导出。",
        sections: [
          {
            id: "build",
            title: "本地构建与测试",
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

// 3. 导出 150 DPI PNG 或纯 Rust 矢量 PDF 1.7
const png = doc.renderPagePng(0, 150);
const pdf = doc.exportPdf();

doc.dispose();`,
              },
            ],
            callout: {
              title: "零后端 WASM 与服务端渲染如何选型？",
              body: "零后端 WASM 适合注重隐私的本地查看器、开源工具与零成本静态托管；若涉及防下载防泄密、全端 1:1 原厂字体、多人共享缓存或超大文档，建议在服务端部署原生 Rust oxpage 引擎。",
            },
          },
          {
            id: "wasm-limitations",
            title: "纯前端 WebAssembly 的固有局限与选型边界",
            paragraphs: [
              "受限于浏览器安全沙箱与运行时机制，纯前端 WASM 方案存在以下客观局限，技术选型时建议提前评估：",
            ],
            table: {
              headers: ["局限维度", "浏览器沙箱客观原因", "何时应切换原生 Rust 服务端"],
              rows: [
                ["字体沙箱与移动端受限", "浏览器禁止静默读取系统字体。仅桌面 Chrome/Edge 支持手动授权同步本机字体；手机（iOS/安卓/微信）、Safari 与 Firefox 只能用随站打包的开源替代字体。", "需要 PC 与手机全端开箱即用的 1:1 微软雅黑/宋体/企业公文字体还原。"],
                ["浏览器内存上限与首屏包体", "WASM 运行在单线程 32 位线性内存中，且首屏需加载 ~2.3 MB（gzip）引擎与开源字体；> 30–50 MB 或多高清大图文档在手机端易卡顿甚至 OOM。", "需要稳定预览 50–500 MB 超大文档或在低配移动端秒开百页 PPT/表格。"],
                ["无法防下载 / 防泄密", "纯前端必须将原始 .docx/.pptx/.xlsx 字节下发至浏览器内存，打开 DevTools Network 即可直接另存原文件。", "涉密/内网文档需要“只看不可下载”、服务端烧录动态防泄密水印与审计。"],
                ["无跨用户共享缓存", "1,000 人查看同一热门文件就会在 1,000 台客户端重复下载与解析，浪费带宽与电量。", "高并发场景需要“服务端解析一次、缓存切片千人毫秒级复用”。"],
                ["扩展格式与交互边界", "纯前端 WASM 聚焦轻量静态 Office/WPS 预览，不含原生 PDF（PDFium）、OFD、CAD、PPTX 完整动画放映与在线协同编辑。", "需要一站式覆盖 Office + WPS + PDF/OFD/CAD、PPTX 动画放映或 Univer 协同编辑。"],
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
        title: "前端主流框架集成指南",
        lead: "开箱即用的 React 19、Next.js、Vue 3、Nuxt 3、Svelte 5、SvelteKit 与原生 TypeScript 完整接入示例，涵盖 Vite / WASM 打包防踩坑、SSR 客户端隔离与内存回收最佳实践。",
        sections: [
          {
            id: "bundler-setup",
            title: "安装与构建工具配置（Vite / SSR）",
            paragraphs: [
              "安装顶层 npm 包 oxpage（gzip 后约 2.3 MB WASM）。如果你使用 Vite（React / Vue / Svelte / Nuxt / SvelteKit），务必将 oxpage 加入 optimizeDeps.exclude，避免 esbuild 预打包破坏同目录 .wasm 文件路径。",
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
                code: `cargo build --release -p oxpage-cli

./target/release/oxpage info examples/samples/oxpage-benchmark-zh.xlsx
./target/release/oxpage render examples/samples/oxpage-launch-deck-zh.pptx -o ./out --format png --dpi 150
./target/release/oxpage render examples/samples/oxpage-whitepaper-zh.docx -o ./out.pdf --format pdf`,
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
                ["格式引擎", "oxpage-docx, oxpage-pptx, oxpage-xlsx, oxpage-legacy, oxpage-chart, oxpage-math", "OOXML/OLE2 解析、187 预设图形、120+ 公式、共享图表、OMML 数学"],
                ["字体与排版", "oxpage-font, oxpage-shaping, oxpage-layout, oxpage-table, oxpage-pagination, oxpage-drawing", "fontdb + ttf-parser、rustybuzz + BiDi、CJK 禁则、跨页排版"],
                ["统一 IR 与渲染", "oxpage-model, oxpage-render", "ScenePage 场景树、安全熔断、SVG、tiny-skia PNG 与 pdf-writer PDF"],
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
