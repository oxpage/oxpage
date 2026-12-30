import type { Lang } from "./i18n";

export type SampleKind = "pptx" | "xlsx" | "docx" | "csv";

export interface ShowcaseItem {
  id: string;
  kind: SampleKind;
  edition: "zh" | "en" | "all";
  file: string;
  initialPage: number;
  thumb: string;
  pagesLabel: Record<Lang, string>;
  en: {
    catLabel: string;
    title: string;
    desc: string;
  };
  zh: {
    catLabel: string;
    title: string;
    desc: string;
  };
}

export const SHOWCASE_CATALOG: ShowcaseItem[] = [
  {
    id: "pptx-zh",
    kind: "pptx",
    edition: "zh",
    file: "oxpage-launch-deck-zh.pptx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-pptx-zh.png",
    pagesLabel: { en: "4 slides · 1.2 MB", zh: "4 页幻灯片 · 1.2 MB" },
    en: {
      catLabel: "PPTX · 中文版",
      title: "oxpage Launch Deck (Chinese Edition)",
      desc: "Widescreen 16:9 Chinese launch deck with glassmorphic artwork, 3-stage pipeline cards, native OOXML column chart, and WASM snippet.",
    },
    zh: {
      catLabel: "PPTX · 中文模板",
      title: "oxpage 发布会演讲稿（中文版 · 4 页）",
      desc: "16:9 宽屏发布会演示文稿，含原创玻璃拟态封面插图、三阶段管线卡片、原生 OOXML 柱状图与浏览器代码演示页。",
    },
  },
  {
    id: "xlsx-zh",
    kind: "xlsx",
    edition: "zh",
    file: "oxpage-benchmark-zh.xlsx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-xlsx-zh.png",
    pagesLabel: { en: "2 sheets · 9.3 KB", zh: "2 个工作表 · 9.3 KB" },
    en: {
      catLabel: "XLSX · 中文版",
      title: "Executive Revenue Dashboard (Chinese)",
      desc: "Univer-inspired financial dashboard with 4 live-formula KPI cards, conditional data bars, RMB formats, and dual column + doughnut charts.",
    },
    zh: {
      catLabel: "XLSX · 中文模板",
      title: "经营业绩与实时公式看板（中文版）",
      desc: "参考现代财务看板设计：4 张实时 SUM/AVERAGE 公式 KPI 卡片、条件格式数据条、人民币/百分比格式与并排双原生图表。",
    },
  },
  {
    id: "docx-zh",
    kind: "docx",
    edition: "zh",
    file: "oxpage-whitepaper-zh.docx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-docx-zh.png",
    pagesLabel: { en: "2 pages · 1.2 MB", zh: "2 页白皮书 · 1.2 MB" },
    en: {
      catLabel: "DOCX · 中文版",
      title: "Pure-Rust Engine Whitepaper (Chinese)",
      desc: "Multi-page Chinese WordprocessingML whitepaper demonstrating CJK kinsoku line-breaking, OpenType shaping, embedded art, callouts, and tables.",
    },
    zh: {
      catLabel: "DOCX · 中文模板",
      title: "oxpage 纯 Rust 文档引擎技术白皮书（中文版）",
      desc: "完整展示中英混排 OpenType 塑形、CJK 标点禁则、嵌入封面与架构管线插图、摘要高亮块与高清样式表格。",
    },
  },
  {
    id: "pptx-chart-zh",
    kind: "pptx",
    edition: "zh",
    file: "oxpage-launch-deck-zh.pptx",
    initialPage: 2,
    thumb: "./oxpage-assets/preview-pptx-chart-zh.png",
    pagesLabel: { en: "Slide 3 · Native Chart", zh: "第 3 页 · 原生图表" },
    en: {
      catLabel: "PPTX · Native Chart",
      title: "Native OOXML Clustered Column Chart (ZH)",
      desc: "Jumps straight to Slide 3 to inspect pure-Rust OOXML chart auto-scaling, axis ticks, gridlines, legend positioning, and multi-series bars.",
    },
    zh: {
      catLabel: "PPTX · 原生图表",
      title: "原生 OOXML 柱状图与性能对比（第 3 页）",
      desc: "点击直达演示文稿第 3 页，实时检阅纯 Rust 图表引擎的坐标轴自动刻度、网格线、图例定位与多系列柱形绘制。",
    },
  },
  {
    id: "pptx-en",
    kind: "pptx",
    edition: "en",
    file: "oxpage-launch-deck-en.pptx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-pptx-en.png",
    pagesLabel: { en: "4 slides · 1.2 MB", zh: "4 页幻灯片 · 1.2 MB" },
    en: {
      catLabel: "PPTX · English",
      title: "oxpage Launch Presentation (4 Slides)",
      desc: "Widescreen 16:9 English deck with embedded glassmorphic hero artwork, 3-stage pipeline layout, native OOXML clustered column chart, and code.",
    },
    zh: {
      catLabel: "PPTX · 英文模板",
      title: "oxpage Launch Presentation（英文版 · 4 页）",
      desc: "英文版 16:9 宽屏发布演示文稿，展示纯 Rust 排版在拉丁字偶距、矢量图标、原生图表与代码卡片上的还原度。",
    },
  },
  {
    id: "xlsx-en",
    kind: "xlsx",
    edition: "en",
    file: "oxpage-benchmark-en.xlsx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-xlsx-en.png",
    pagesLabel: { en: "2 sheets · 8.9 KB", zh: "2 个工作表 · 8.9 KB" },
    en: {
      catLabel: "XLSX · English",
      title: "Executive Revenue & Formula Dashboard",
      desc: "Multi-sheet financial model with live SUM/AVERAGE formulas, pastel KPI cards, conditional-formatting data bars, and dual native charts.",
    },
    zh: {
      catLabel: "XLSX · 英文模板",
      title: "Executive Revenue Dashboard（英文版）",
      desc: "英文版多工作表实时公式看板，包含美元货币格式、动态 KPI 卡片、条件格式数据条与双原生 OOXML 图表。",
    },
  },
  {
    id: "docx-en",
    kind: "docx",
    edition: "en",
    file: "oxpage-whitepaper-en.docx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-docx-en.png",
    pagesLabel: { en: "2 pages · 1.2 MB", zh: "2 页白皮书 · 1.2 MB" },
    en: {
      catLabel: "DOCX · English",
      title: "Pure-Rust Document Engine Whitepaper",
      desc: "Multi-page English WordprocessingML technical whitepaper demonstrating OpenType shaping, embedded illustrations, shaded callout blocks, and tables.",
    },
    zh: {
      catLabel: "DOCX · 英文模板",
      title: "Pure-Rust Engine Whitepaper（英文版）",
      desc: "英文版 2 页技术白皮书，展示多页段落分页、内嵌高清插图、摘要高亮块与规范表格边框渲染。",
    },
  },
  {
    id: "pptx-chart-en",
    kind: "pptx",
    edition: "en",
    file: "oxpage-launch-deck-en.pptx",
    initialPage: 2,
    thumb: "./oxpage-assets/preview-pptx-chart-en.png",
    pagesLabel: { en: "Slide 3 · Native Chart", zh: "第 3 页 · 原生图表" },
    en: {
      catLabel: "PPTX · Native Chart",
      title: "Native OOXML Clustered Column Chart",
      desc: "Jumps straight to Slide 3 to inspect pure-Rust OOXML chart auto-scaling, axis ticks, gridlines, legend positioning, and multi-series bars.",
    },
    zh: {
      catLabel: "PPTX · 原生图表",
      title: "原生 OOXML 柱状图（英文版第 3 页）",
      desc: "直达第 3 页检阅原生 OOXML 柱状图坐标轴自动刻度、网格线与图例渲染。",
    },
  },
  {
    id: "csv",
    kind: "csv",
    edition: "all",
    file: "revenue-summary.csv",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-csv.png",
    pagesLabel: { en: "1 sheet · 316 B", zh: "1 个数据表 · 316 B" },
    en: {
      catLabel: "CSV · Streaming",
      title: "Streaming CSV Revenue Ledger",
      desc: "Automatic UTF-8 / GBK encoding detection streamed directly into the columnar SoA spreadsheet layout engine with instant SVG & vector PDF export.",
    },
    zh: {
      catLabel: "CSV · 流式表格",
      title: "流式 CSV 营收汇总数据表",
      desc: "自动识别 UTF-8 / GBK 编码并流式装入列式 SoA 表格引擎，支持即时打印分页、虚拟视口与矢量 PDF 导出。",
    },
  },
];

export function getLocalizedCatalog(lang: Lang): ShowcaseItem[] {
  return SHOWCASE_CATALOG.filter((item) => item.edition === lang || item.edition === "all");
}

export function getPrimarySampleIdForKind(kind: SampleKind, lang: Lang): string {
  if (kind === "csv") return "csv";
  return `${kind}-${lang}`;
}

export interface CodeTab {
  label: string;
  code: string;
}

export function getSnippetForFile(filename: string, lang: Lang): CodeTab[] {
  const isZh = lang === "zh";
  return [
    {
      label: "React",
      code: `import { useEffect, useRef, useState } from "react";
import { createOxPage, type OxPageHandle } from "oxpage";

export function OfficePreview() {
  const docRef = useRef<OxPageHandle | null>(null);
  const [svg, setSvg] = useState("");
  const [page, setPage] = useState(0);
  const [pageCount, setPageCount] = useState(0);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      // ${isZh ? "1. 初始化零后端 WebAssembly 引擎" : "1. Initialize zero-backend WebAssembly engine"}
      const engine = await createOxPage();
      const res = await fetch("./samples/${filename}");
      const doc = await engine.open("${filename}", await res.arrayBuffer());
      if (cancelled) {
        doc.dispose();
        return;
      }
      docRef.current = doc;
      setPageCount(doc.pageCount);
      setSvg(doc.renderPageSvg(0));
    })();
    return () => {
      cancelled = true;
      docRef.current?.dispose();
      docRef.current = null;
    };
  }, []);

  const goTo = (next: number) => {
    if (!docRef.current) return;
    setPage(next);
    setSvg(docRef.current.renderPageSvg(next));
  };

  return (
    <div>
      <button disabled={page <= 0} onClick={() => goTo(page - 1)}>Prev</button>
      <span>{page + 1} / {pageCount}</span>
      <button disabled={page + 1 >= pageCount} onClick={() => goTo(page + 1)}>Next</button>
      <div dangerouslySetInnerHTML={{ __html: svg }} />
    </div>
  );
}`,
    },
    {
      label: "Vue 3",
      code: `<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { createOxPage, type OxPageHandle } from "oxpage";

const doc = shallowRef<OxPageHandle | null>(null);
const svg = ref("");
const page = ref(0);
const pageCount = ref(0);

onMounted(async () => {
  // ${isZh ? "在客户端挂载后初始化 WASM 并渲染首页" : "Initialize WASM on client mount and render page 0"}
  const engine = await createOxPage();
  const res = await fetch("./samples/${filename}");
  const handle = await engine.open("${filename}", await res.arrayBuffer());
  doc.value = handle;
  pageCount.value = handle.pageCount;
  svg.value = handle.renderPageSvg(0);
});

function goTo(next: number) {
  if (!doc.value) return;
  page.value = next;
  svg.value = doc.value.renderPageSvg(next);
}

onBeforeUnmount(() => {
  doc.value?.dispose();
});
</script>

<template>
  <div>
    <button :disabled="page <= 0" @click="goTo(page - 1)">Prev</button>
    <span>{{ page + 1 }} / {{ pageCount }}</span>
    <button :disabled="page + 1 >= pageCount" @click="goTo(page + 1)">Next</button>
    <div v-html="svg" />
  </div>
</template>`,
    },
    {
      label: "Svelte 5",
      code: `<script lang="ts">
  import { createOxPage, type OxPageHandle } from "oxpage";

  let doc = $state<OxPageHandle | null>(null);
  let svg = $state("");
  let page = $state(0);
  let pageCount = $state(0);

  $effect(() => {
    let cancelled = false;
    (async () => {
      // ${isZh ? "在浏览器中加载 oxpage WASM 并解析文档" : "Load oxpage WASM in the browser and open document"}
      const engine = await createOxPage();
      const res = await fetch("./samples/${filename}");
      const handle = await engine.open("${filename}", await res.arrayBuffer());
      if (cancelled) {
        handle.dispose();
        return;
      }
      doc = handle;
      pageCount = handle.pageCount;
      svg = handle.renderPageSvg(0);
    })();
    return () => {
      cancelled = true;
      doc?.dispose();
      doc = null;
    };
  });

  function goTo(next: number) {
    if (!doc) return;
    page = next;
    svg = doc.renderPageSvg(next);
  }
</script>

<button disabled={page <= 0} onclick={() => goTo(page - 1)}>Prev</button>
<span>{page + 1} / {pageCount}</span>
<button disabled={page + 1 >= pageCount} onclick={() => goTo(page + 1)}>Next</button>
<div>{@html svg}</div>`,
    },
    {
      label: "Vanilla TS",
      code: `import { createOxPage } from "oxpage";

// ${isZh ? "纯浏览器原生 TypeScript / JS，无需任何前端框架" : "Pure browser TypeScript / JS with zero framework dependencies"}
const engine = await createOxPage();
const input = document.querySelector<HTMLInputElement>("#file-input")!;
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
      label: "Rust",
      code: `// Cargo.toml: oxpage = "0.1"
fn main() -> Result<(), oxpage::OxPageError> {
    // ${isZh ? "3 行代码完成解析、公式计算、分页与矢量 PDF / PNG 导出" : "Parse, evaluate formulas, paginate, and export in 3 lines"}
    let mut doc = oxpage::open("examples/samples/${filename}")?;
    doc.export_pdf("output.pdf")?;
    doc.export_pngs("./out", 150.0)?;
    Ok(())
}`,
    },
    {
      label: "CLI",
      code: `# ${isZh ? "查看页数、尺寸与工作表元信息" : "Inspect pages, dimensions, and sheet names"}
oxpage info examples/samples/${filename}

# ${isZh ? "导出 150 DPI PNG 或纯 Rust 矢量 PDF 1.7" : "Render to 150 DPI PNG or pure-Rust vector PDF 1.7"}
oxpage render examples/samples/${filename} -o ./out --format png --dpi 150
oxpage render examples/samples/${filename} -o ./output.pdf --format pdf`,
    },
  ];
}
