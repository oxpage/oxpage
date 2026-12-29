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
      { id: "arch", label: "Architecture & Pages" },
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
              headers: ["Format", "Status", "Highlights"],
              rows: [
                ["DOCX (.docx)", "Production", "OpenType shaping, CJK kinsoku, tables, DrawingML/VML, OMML math, fields"],
                ["PPTX (.pptx)", "Production", "187 ECMA-376 preset shapes, linear-RGB colors, effects, EMF/WMF/SVG, charts"],
                ["XLSX (.xlsx)", "Production", "1M-row columnar SoA grid, 120+ formulas, numFmts, data bars, charts, print/viewport"],
                ["CSV / TSV", "Production", "Automatic UTF-8 / GBK detection via chardetng"],
                ["DOC / XLS / PPT", "Preview", "Pure-Rust CFBF/OLE2 binary decoders + OOXML Standard/Agile decryption"],
              ],
            },
          },
        ],
      },
      {
        slug: "wasm-sdk",
        group: "sdk",
        badge: "@oxpage/wasm",
        shortTitle: "Browser WASM SDK",
        title: "Zero-Backend Browser SDK (@oxpage/wasm)",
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
                code: `import { createOxPage } from "@oxpage/wasm";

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
              body: "Pure WASM is ideal for offline viewers, privacy-first apps, and zero-cost GitHub Pages hosting. For DRM anti-download protection, server-side pixel watermarks, or 100 MB+ corporate documents without client font downloads, deploy the native Rust oxpage binary on your backend.",
            },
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
        badge: "18 Crates · Pages",
        shortTitle: "Architecture & Pages",
        title: "Workspace Architecture & GitHub Pages Deployment",
        lead: "How oxpage achieves millisecond latency, #![forbid(unsafe_code)] memory safety, and zero-backend React + GitHub Pages static deployment.",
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
            id: "pages-deploy",
            title: "Zero-Backend GitHub Pages Deployment",
            paragraphs: [
              "This React + shadcn/ui Playground, Showcase, and Documentation app is built by Vite (base: './') and packaged into _site/ by scripts/build-pages.sh. GitHub Actions (.github/workflows/pages.yml) deploys automatically on every push to main.",
            ],
            codeTabs: [
              {
                label: "Build Static Site",
                code: `# 1. Build @oxpage/wasm (Release + wasm-opt -Oz)
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build

# 2. Build React + shadcn/ui app & assemble GitHub Pages bundle into _site/
bash scripts/build-pages.sh _site`,
              },
            ],
            callout: {
              title: "Enable GitHub Pages in 1 Click",
              body: "In your GitHub repository go to Settings → Pages → Build and deployment → Source: GitHub Actions. Pushing to main publishes the live site automatically.",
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
      { id: "arch", label: "架构与 Pages 部署" },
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
              headers: ["格式", "状态", "核心能力"],
              rows: [
                ["DOCX (.docx)", "生产可用", "OpenType 塑形、中日韩禁则、跨页表、DrawingML/VML、OMML 数学公式、动态域"],
                ["PPTX (.pptx)", "生产可用", "全量 187 种 ECMA-376 预设图形、Linear-RGB、特效滤镜、EMF/WMF/SVG、图表"],
                ["XLSX (.xlsx)", "生产可用", "百万行列式 SoA 网格、120+ 实时公式、数字格式、条件格式数据条、原生图表"],
                ["CSV / TSV", "生产可用", "chardetng 自动识别 UTF-8 / GBK 编码并流式装载"],
                ["DOC / XLS / PPT", "预览阶段", "纯 Rust CFBF/OLE2 二进制解码 + OOXML Standard/Agile 加密解密"],
              ],
            },
          },
        ],
      },
      {
        slug: "wasm-sdk",
        group: "sdk",
        badge: "@oxpage/wasm",
        shortTitle: "浏览器 WASM SDK",
        title: "零后端浏览器离线 SDK（@oxpage/wasm）",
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
                code: `import { createOxPage } from "@oxpage/wasm";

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
              body: "零后端 WASM 适合注重隐私的本地查看器、开源工具与零成本 GitHub Pages 静态托管；如果业务需要防下载防泄密水印、超大文档服务端缓存秒开或全量中文字体免客户端下载，可在服务端直接运行原生 Rust oxpage 引擎。",
            },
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
        badge: "18 Crates · Pages",
        shortTitle: "架构与 Pages 部署",
        title: "工作区架构与 GitHub Pages 静态部署",
        lead: "解析 oxpage 如何通过 18 个纯 Rust crate 实现毫秒级冷启动、内存安全以及 React + shadcn/ui 示例站的 GitHub Pages 零后端自动发布。",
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
            id: "pages-deploy",
            title: "GitHub Pages 自动部署",
            paragraphs: [
              "当前示例站基于 React 19 + Vite + Tailwind CSS v4 + shadcn/ui 构建（相对路径 base: './'），由 scripts/build-pages.sh 打包为纯静态产物（含 .nojekyll 与 404.html），并通过 .github/workflows/pages.yml 在推送 main 时自动发布到 GitHub Pages。",
            ],
            codeTabs: [
              {
                label: "本地打包静态站",
                code: `# 1. 构建 @oxpage/wasm（wasm-release + wasm-opt -Oz）
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build

# 2. 构建 React + shadcn/ui 并打包 GitHub Pages 产物至 _site/
bash scripts/build-pages.sh _site`,
              },
            ],
            callout: {
              title: "一键开启 GitHub Pages",
              body: "在 GitHub 仓库进入 Settings → Pages → Build and deployment → Source 选择 GitHub Actions，后续每次 push 到 main 都会自动更新线上演示站。",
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
