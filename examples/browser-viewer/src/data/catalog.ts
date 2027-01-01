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
    pagesLabel: { en: "4 slides · 1.2 MB", zh: "4 页 · 1.2 MB" },
    en: {
      catLabel: "PPTX · ZH",
      title: "oxpage Launch Deck (ZH)",
      desc: "16:9 widescreen deck with hero art, pipeline cards, native OOXML chart, and code slide.",
    },
    zh: {
      catLabel: "PPTX",
      title: "oxpage 发布会演讲稿（4 页）",
      desc: "16:9 宽屏演示稿：封面插图、管线卡片、原生 OOXML 柱状图与代码页。",
    },
  },
  {
    id: "xlsx-zh",
    kind: "xlsx",
    edition: "zh",
    file: "oxpage-benchmark-zh.xlsx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-xlsx-zh.png",
    pagesLabel: { en: "2 sheets · 9.3 KB", zh: "2 表 · 9.3 KB" },
    en: {
      catLabel: "XLSX · ZH",
      title: "Executive Revenue Dashboard (ZH)",
      desc: "Live SUM/AVERAGE KPI cards, data bars, RMB formatting, and dual native charts.",
    },
    zh: {
      catLabel: "XLSX",
      title: "经营业绩与公式看板",
      desc: "SUM/AVERAGE 实时公式卡片、条件格式数据条与双原生图表。",
    },
  },
  {
    id: "docx-zh",
    kind: "docx",
    edition: "zh",
    file: "oxpage-whitepaper-zh.docx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-docx-zh.png",
    pagesLabel: { en: "2 pages · 1.2 MB", zh: "2 页 · 1.2 MB" },
    en: {
      catLabel: "DOCX · ZH",
      title: "Pure-Rust Engine Whitepaper (ZH)",
      desc: "CJK kinsoku line-breaking, OpenType shaping, embedded art, callouts, and styled tables.",
    },
    zh: {
      catLabel: "DOCX",
      title: "纯 Rust 文档引擎技术白皮书",
      desc: "中英混排塑形、CJK 标点禁则、嵌入插图、高亮块与规范表格。",
    },
  },
  {
    id: "pptx-chart-zh",
    kind: "pptx",
    edition: "zh",
    file: "oxpage-launch-deck-zh.pptx",
    initialPage: 2,
    thumb: "./oxpage-assets/preview-pptx-chart-zh.png",
    pagesLabel: { en: "Slide 3 · Chart", zh: "第 3 页 · 图表" },
    en: {
      catLabel: "PPTX · Chart",
      title: "Native OOXML Column Chart (ZH)",
      desc: "Slide 3 showcasing auto-scaled axes, gridlines, legends, and multi-series bars.",
    },
    zh: {
      catLabel: "PPTX · 图表",
      title: "原生 OOXML 柱状图（第 3 页）",
      desc: "展示纯 Rust 图表引擎的自动刻度、网格线、图例与多系列柱形。",
    },
  },
  {
    id: "pptx-en",
    kind: "pptx",
    edition: "en",
    file: "oxpage-launch-deck-en.pptx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-pptx-en.png",
    pagesLabel: { en: "4 slides · 1.2 MB", zh: "4 页 · 1.2 MB" },
    en: {
      catLabel: "PPTX",
      title: "oxpage Launch Presentation",
      desc: "16:9 widescreen deck with hero artwork, pipeline layout, native column chart, and code.",
    },
    zh: {
      catLabel: "PPTX · EN",
      title: "oxpage Launch Presentation（英文版）",
      desc: "16:9 英文演示稿：拉丁字偶距、矢量图标、原生图表与代码页。",
    },
  },
  {
    id: "xlsx-en",
    kind: "xlsx",
    edition: "en",
    file: "oxpage-benchmark-en.xlsx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-xlsx-en.png",
    pagesLabel: { en: "2 sheets · 8.9 KB", zh: "2 表 · 8.9 KB" },
    en: {
      catLabel: "XLSX",
      title: "Revenue & Formula Dashboard",
      desc: "Multi-sheet model with live SUM/AVERAGE formulas, KPI cards, data bars, and dual charts.",
    },
    zh: {
      catLabel: "XLSX · EN",
      title: "Revenue Dashboard（英文版）",
      desc: "多工作表实时公式看板、KPI 卡片、条件格式数据条与双原生图表。",
    },
  },
  {
    id: "docx-en",
    kind: "docx",
    edition: "en",
    file: "oxpage-whitepaper-en.docx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-docx-en.png",
    pagesLabel: { en: "2 pages · 1.2 MB", zh: "2 页 · 1.2 MB" },
    en: {
      catLabel: "DOCX",
      title: "Pure-Rust Engine Whitepaper",
      desc: "Multi-page WordprocessingML layout with OpenType shaping, illustrations, callouts, and tables.",
    },
    zh: {
      catLabel: "DOCX · EN",
      title: "Pure-Rust Whitepaper（英文版）",
      desc: "2 页英文技术白皮书：多页分页、内嵌插图、高亮块与表格。",
    },
  },
  {
    id: "pptx-chart-en",
    kind: "pptx",
    edition: "en",
    file: "oxpage-launch-deck-en.pptx",
    initialPage: 2,
    thumb: "./oxpage-assets/preview-pptx-chart-en.png",
    pagesLabel: { en: "Slide 3 · Chart", zh: "第 3 页 · 图表" },
    en: {
      catLabel: "PPTX · Chart",
      title: "Native OOXML Column Chart",
      desc: "Slide 3 showcasing auto-scaled axes, gridlines, legends, and multi-series bars.",
    },
    zh: {
      catLabel: "PPTX · 图表",
      title: "原生 OOXML 柱状图（英文版）",
      desc: "直达第 3 页查看原生柱状图自动刻度、网格线与图例。",
    },
  },
  {
    id: "wps-academic-thesis",
    kind: "docx",
    edition: "all",
    file: "wps-academic-thesis.docx",
    initialPage: 2,
    thumb: "./oxpage-assets/preview-wps-academic-thesis.png",
    pagesLabel: { en: "4 pages · 7.8 KB", zh: "4 页 · 7.8 KB" },
    en: {
      catLabel: "DOCX · OMML & Thesis",
      title: "Academic Thesis with OMML Math & Three-Line Tables",
      desc: "Roman front-matter TOC with dot leaders, bilingual STYLEREF headers, OMML formulas in tables, and AutoFit three-line tables.",
    },
    zh: {
      catLabel: "DOCX · 学位论文",
      title: "中文学位论文与 OMML 数学公式模板",
      desc: "封面 titlePg、罗马页码与目录点状前导符、双语 STYLEREF 奇偶页眉、表格内 OMML 公式与三线表整词 AutoFit。",
    },
  },
  {
    id: "wps-gov-redhead",
    kind: "docx",
    edition: "all",
    file: "wps-gov-redhead.docx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-wps-gov-redhead.png",
    pagesLabel: { en: "3 pages · 39 KB", zh: "3 页 · 39 KB" },
    en: {
      catLabel: "DOCX · GB/T 9704",
      title: "GB/T 9704 Official Red-Header Document",
      desc: "Standard Chinese official document with crimson banner, red divider rule, hexagonal bracket kinsoku, and centered footer numbering.",
    },
    zh: {
      catLabel: "DOCX · 红头公文",
      title: "GB/T 9704 党政机关红头公文模板",
      desc: "还原标准红头版头、红色分割线、公文六角括号〔〕避头尾禁则与底部“— 1 —”公文页码规范。",
    },
  },
  {
    id: "wps-financial-charts",
    kind: "xlsx",
    edition: "all",
    file: "wps-financial-charts.xlsx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-wps-financial-charts.png",
    pagesLabel: { en: "1 sheet · 7.2 KB", zh: "1 表 · 7.2 KB" },
    en: {
      catLabel: "XLSX · Multi-Chart",
      title: "Financial Cashflow & Regional Margin Analytics",
      desc: "Landscape print-fit workbook with live SUM/AVERAGE formulas, multi-series line chart, and horizontal regional bar chart.",
    },
    zh: {
      catLabel: "XLSX · 多维图表",
      title: "年度财务现金流与区域毛利分析报表",
      desc: "单页横向自适应打印排版：SUM/AVERAGE 实时求值、多系列现金流折线图与大区业绩横向条形图。",
    },
  },
  {
    id: "oxpage-modern-showcase",
    kind: "pptx",
    edition: "all",
    file: "oxpage-modern-showcase.pptx",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-modern-showcase.png",
    pagesLabel: { en: "4 slides · 13 KB", zh: "4 页 · 13 KB" },
    en: {
      catLabel: "PPTX · 3D & ChartEx",
      title: "3D Perspective Charts, ChartEx, WordArt & SmartArt",
      desc: "4-slide deck with 3D extruded column & pie, ChartEx waterfall & 2-level treemap, Bubble/OHLC Stock/3D Surface, gradient WordArt & uncached SmartArt.",
    },
    zh: {
      catLabel: "PPTX · 3D 与 ChartEx",
      title: "3D 透视图表、ChartEx 瀑布/树状图、渐变艺术字与 SmartArt",
      desc: "4 页综合演示：3D 挤出柱状/饼图、Office 2016+ 瀑布与多级树状图、气泡/股价/3D 曲面图、渐变描边艺术字及无缓存 SmartArt 自动布局。",
    },
  },
  {
    id: "oxpage-modern-charts",
    kind: "pptx",
    edition: "all",
    file: "oxpage-modern-showcase.pptx",
    initialPage: 3,
    thumb: "./oxpage-assets/preview-modern-charts.png",
    pagesLabel: { en: "Slide 4 · Charts", zh: "第 4 页 · 图表" },
    en: {
      catLabel: "PPTX · Bubble / Stock / Surface",
      title: "Bubble, OHLC Candlestick Stock & 3D Surface Charts",
      desc: "Slide 4 showcasing pure-Rust DrawingML bubble sizing, OHLC stock candlesticks, and 3D elevation surface mesh rendering.",
    },
    zh: {
      catLabel: "PPTX · 气泡 / 股价 / 曲面",
      title: "气泡图、OHLC 股价 K 线与 3D 曲面图",
      desc: "直达第 4 页查看纯 Rust 图表引擎对气泡尺寸映射、OHLC 股价烛图与 3D 曲面网格的高保真渲染。",
    },
  },
  {
    id: "csv",
    kind: "csv",
    edition: "all",
    file: "revenue-summary.csv",
    initialPage: 0,
    thumb: "./oxpage-assets/preview-csv.png",
    pagesLabel: { en: "1 sheet · 316 B", zh: "1 表 · 316 B" },
    en: {
      catLabel: "CSV",
      title: "Streaming CSV Revenue Ledger",
      desc: "Auto UTF-8 / GBK detection into the columnar SoA grid with instant SVG & PDF export.",
    },
    zh: {
      catLabel: "CSV",
      title: "流式 CSV 营收汇总表",
      desc: "自动识别 UTF-8 / GBK，支持打印分页、虚拟视口与矢量 PDF 导出。",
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
      code: `// Cargo.toml: oxpage = "0.8"
fn main() -> Result<(), oxpage::OxPageError> {
    // ${isZh ? "3 行代码完成解析、公式计算、分页与矢量 PDF 1.7（含书签与内外链）/ PNG 导出" : "Parse, evaluate formulas, paginate, and export vector PDF 1.7 (outlines & links) / PNG in 3 lines"}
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
