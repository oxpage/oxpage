<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./assets/oxpage-banner-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="./assets/oxpage-banner.svg" />
    <img src="./assets/oxpage-banner.svg" alt="oxpage — 纯 Rust 零 AGPL 跨平台 Office 文档排版渲染引擎" width="100%" />
  </picture>
</p>

<p align="center">
  <a href="./README.md">English</a> ·
  <a href="./README.zh-CN.md"><strong>简体中文</strong></a> ·
  <a href="./docs/architecture.md">架构设计</a> ·
  <a href="./ROADMAP.md">路线图</a> ·
  <a href="https://oxpage.cc/zh-CN/">在线演示与文档</a>
</p>

<p align="center">
  <a href="https://crates.io/crates/oxpage"><img src="https://img.shields.io/crates/v/oxpage.svg" alt="crates.io: oxpage" /></a>
  <a href="https://www.npmjs.com/package/oxpage"><img src="https://img.shields.io/npm/v/oxpage.svg" alt="npm: oxpage" /></a>
  <img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-2563eb.svg" alt="MIT OR Apache-2.0" />
  <img src="https://img.shields.io/badge/rust-2024%20(MSRV%201.88)-orange.svg" alt="Rust Edition 2024" />
  <img src="https://img.shields.io/badge/unsafe-forbid-10b981.svg" alt="禁止 unsafe" />
  <img src="https://img.shields.io/badge/wasm-2.5%20MB%20gzipped-8b5cf6.svg" alt="WASM 2.5 MB gzipped" />
  <img src="https://img.shields.io/badge/AGPL-zero-0f172a.svg" alt="零 AGPL" />
</p>

**oxpage** 是一个纯 Rust、内存安全、零 AGPL 依赖的跨平台 Office 文档排版与渲染引擎。无需安装 LibreOffice、无需无头浏览器，单二进制或浏览器 WebAssembly 即可将主流办公文档高保真渲染为 **SVG、PNG（`tiny-skia`）与纯 Rust 矢量 PDF 1.7**。**在线演示与文档：** [https://oxpage.cc/zh-CN/](https://oxpage.cc/zh-CN/)

> **支持格式一览（`v0.9.1` 输入 → 输出）**
> - **OOXML 与数据输入**：`.docx` · `.pptx` · `.xlsx` · `.xlsm` · `.csv` · `.tsv`（自动识别 UTF-8 / GBK）· 密码加密 OOXML 与旧版 Office（AES / RC4）
> - **WPS、旧版与开放格式**：`.wps` · `.et` · `.dps`（自动识别 OOXML / OLE2 容器）· 二进制 Office 97–2003（`.doc` · `.xls` · `.ppt`）· `.rtf` · `.odt` · `.ods` · `.odp`
> - **统一输出后端**：**SVG**（内嵌图片矢量预览）· **PNG**（`tiny-skia`，36–300 DPI）· **矢量 PDF 1.7**（`pdf-writer`，含 `/Outlines` 书签目录树、可点击外链 URL 与内部 `#anchor` GoTo 跳转）· **流式首屏逐页渲染**与 **XLSX 虚拟视口**

<p align="center">
  <a href="https://oxpage.cc/zh-CN/">
    <img src="./assets/oxpage-demo.gif" alt="oxpage 浏览器 WebAssembly 离线预览演示 — PPTX / XLSX / DOCX 实时渲染与集成代码" width="100%" />
  </a>
  <br/>
  <sub><strong>100% 浏览器 WebAssembly 零上传离线演示（<a href="https://oxpage.cc/zh-CN/">oxpage.cc</a>）</strong> — PPTX / XLSX / DOCX 毫秒级矢量渲染，点击直接体验。</sub>
</p>

---

## 真实渲染效果（由 `oxpage` 自身实时渲染）

以下四张展示图均直接由 `oxpage render --format png --dpi 144` 渲染 [`examples/samples/`](./examples/samples) 中的原创中文演示模板生成（零外部办公套件依赖）：

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./assets/preview-pptx-zh.png" alt="oxpage 中文 PPT 封面渲染" width="100%" /><br/>
      <sub><strong>PPTX 发布会演示稿</strong> — <code>oxpage-launch-deck-zh.pptx</code>（视觉封面 + 嵌入配图）</sub>
    </td>
    <td align="center" width="50%">
      <img src="./assets/preview-pptx-chart-zh.png" alt="oxpage 中文 PPT 原生图表渲染" width="100%" /><br/>
      <sub><strong>PPTX 原生 OOXML 图表</strong> — <code>oxpage-launch-deck-zh.pptx</code>（第 3 页 · <code>c:chartSpace</code>）</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="./assets/preview-xlsx-zh.png" alt="oxpage 中文 Excel 经营看板渲染" width="100%" /><br/>
      <sub><strong>XLSX 经营业绩看板</strong> — <code>oxpage-benchmark-zh.xlsx</code>（实时公式、数据条与双图表）</sub>
    </td>
    <td align="center" width="50%">
      <img src="./assets/preview-docx-zh.png" alt="oxpage 中文 Word 白皮书渲染" width="100%" /><br/>
      <sub><strong>DOCX 技术白皮书</strong> — <code>oxpage-whitepaper-zh.docx</code>（中英混排、插图与样式表）</sub>
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="./assets/preview-modern-showcase.png" alt="oxpage ChartEx 瀑布图、多级树状图与渐变艺术字渲染" width="85%" /><br/>
      <sub><strong>ChartEx 与渐变艺术字</strong> — <code>oxpage-modern-showcase.pptx</code>（Office 2016+ 瀑布图、多级树状图、渐变描边艺术字与无缓存 SmartArt）</sub>
    </td>
  </tr>
</table>

---

## 为什么选择 `oxpage`？

| 对比维度 | **oxpage（纯 Rust）** | LibreOffice Headless | OnlyOffice Docs | 前端 JS 解析器（mammoth / SheetJS） |
| --- | --- | --- | --- | --- |
| **开源协议** | **MIT OR Apache-2.0** | MPL-2.0 / LGPL | AGPL-3.0（强传染） | BSD / Apache / 商业 |
| **运行依赖** | **单一二进制 / WASM** | ~600 MB 套件 + 进程守护 | 多容器重型服务 | 浏览器 / Node.js |
| **解析 + 排版耗时** | **2.7 – 4.4 ms**（见下方实测） | 800 – 2,500 ms 进程启动 | 300 – 1,200 ms 网络转换 | 快，但缺少精确版式分页 |
| **浏览器离线 WASM** | **完整支持 SVG / PNG / 矢量 PDF** | 不支持 | 必须依赖服务端 | 仅 HTML 近似展示 |
| **内存与安全隔离** | **`#![forbid(unsafe_code)]`** | C++（需额外沙箱隔离） | C++ | JS/TS |
| **百万行大表格** | **列式 SoA 紧凑块 + 亚毫秒视口** | 高内存 / 易卡顿 | 依赖大内存服务器 | 浏览器易 OOM |

---

## 3 行代码快速上手

### Rust 后端嵌入（统一门面 `oxpage`）

```bash
cargo add oxpage
```

```rust
let mut doc = oxpage::open("examples/samples/oxpage-whitepaper-zh.docx")?;
doc.export_pdf("whitepaper.pdf")?;
doc.export_pngs("./out", 150.0)?;
```

### 命令行工具（`oxpage`）

```bash
cargo install oxpage-cli

# 查看文档页数、页面物理尺寸与工作表列表
oxpage info examples/samples/oxpage-benchmark-zh.xlsx

# 将 DOCX / PPTX / XLSX / CSV / 旧版 Office 渲染为 PNG、SVG 或矢量 PDF
oxpage render examples/samples/oxpage-launch-deck-zh.pptx -o ./out --format png --dpi 150
oxpage render examples/samples/oxpage-whitepaper-zh.docx -o ./whitepaper.pdf --format pdf
```

### 浏览器 WebAssembly 与官方框架 SDK（`oxpage`）

> 单个 npm 包内置全部主流前端框架子路径导出（`oxpage/react`、`oxpage/vue`、`oxpage/svelte`、`oxpage/element`），支持 **React 18/19、Next.js、Vue 3、Nuxt 3、Svelte 4/5、Web Component 与原生 TS**：[框架集成指南 →](https://oxpage.cc/zh-CN/#docs/frameworks)

```tsx
// 开箱即用 React 组件（同步提供 oxpage/vue、oxpage/svelte、oxpage/element）
import { OxPageViewer } from "oxpage/react";
export function Preview({ file }: { file: File | null }) {
  return <OxPageViewer src={file} worker style={{ height: 680 }} />;
}
```

```ts
import { createOxPageWorker } from "oxpage";

// 或直接使用底层 Web Worker / createOxPage() API
const oxpage = await createOxPageWorker();
const doc = await oxpage.openFile(selectedFile);

previewEl.innerHTML = await doc.renderPageSvg(0);
const pngBytes = await doc.renderPagePng(0, 150);
const pdfBytes = await doc.exportPdf(); // 自动字体子集化的纯矢量 PDF 1.7
await doc.dispose();
```

一键启动基于 React + shadcn/ui 的零后端浏览器在线演示、案例与文档站（推送 `main` 即通过 `.github/workflows/pages.yml` 自动部署至 GitHub Pages）：

```bash
pnpm --dir packages/wasm install
pnpm --dir packages/wasm build
pnpm --dir examples/browser-viewer install
pnpm --dir examples/browser-viewer dev
# 浏览器打开 http://127.0.0.1:4173
```

#### 坦诚说明：纯前端 WASM 的固有局限（何时应选原生 Rust 服务端）

纯前端浏览器 WebAssembly 非常适合隐私优先的本地离线查看器与零后端静态托管，但受限于浏览器沙箱存在以下客观局限——涉及下列场景请直接部署**原生 Rust 服务端**：

| 纯前端 WASM 局限 | 客观原因 | 原生 Rust 服务端解法 |
| --- | --- | --- |
| **字体沙箱与移动端受限** | 浏览器禁止静默读取系统字体；仅桌面 Chrome/Edge 可手动授权同步本机字体，手机端（iOS/安卓/微信）、Safari 与 Firefox 只能使用内置开源替代字，密排中文公文/微软雅黑可能存在细微折行差异。 | 服务端直挂 Windows / 企业原厂字库，PC 与手机**全端开箱 1:1 像素一致**。 |
| **浏览器内存上限与首屏包体** | 单线程 32 位 WASM 线性内存 + 首屏需下载 ~2.3 MB（gzip）引擎与开源字体；超过 30–50 MB 或多图大文档在手机端易卡顿/OOM。 | 原生 Rust 服务端单进程 `≤ 200 MB` 内存，轻松处理百页大图与超大表格。 |
| **无法防下载 / 防泄密** | 纯前端必须将原始 `.docx`/`.pptx`/`.xlsx` 文件字节下发到浏览器，打开开发者工具即可直接另存源文件。 | 服务端渲染仅下发页面视图/切片，原生支持防下载、动态防泄密水印与权限审计。 |
| **无跨用户共享缓存** | 1,000 人查看同一文档会在各自设备重复下载与解析。 | 服务端解析一次并缓存切片，千人并发毫秒级复用。 |

---

## 可复现性能基准

在 Linux x86_64 环境下直接运行 `bash scripts/bench.sh` 实测（`target/release/oxpage`，`SharedFontManager` 复用字体缓存）：

| 测试样例 | 页数 | 解析 + 排版 | 150 DPI PNG 导出 | 纯 Rust 矢量 PDF 导出 |
| --- | ---: | ---: | ---: | ---: |
| `quarterly-report.docx`（表格 + 提示块 + 排版） | 1 | **4.07 ms** | 19.43 ms | 16.96 ms |
| `architecture-deck.pptx`（渐变 + 预设图形） | 2 | **2.71 – 2.83 ms** | 33.47 ms | 17.58 ms |
| `financial-model.xlsx`（多 Sheet + 实时 `SUM` 公式） | 3 | **3.62 – 4.40 ms** | 37.10 ms | 16.39 ms |
| `oxpage` 体积（`wasm-release`） | — | **2.5 MB gzip**（配合 `wasm-opt -Oz` 可进一步压缩） | 四格式全量 E2E 仅 **140.5 ms** | — |

---

## 格式与能力支持矩阵

### 支持的输入格式

| 格式类别 | 扩展名 | 支持状态 | 核心能力 |
| --- | --- | :---: | --- |
| **Word 文档** | `.docx` | ✅ 生产可用 | 样式继承、中日韩禁则与方正公文字体映射、竖排表格与文本框、页眉斜排/图片水印、**流式首屏分页（`stream_pages`）**、**只读复选框表单控件（`<w14:checkbox>` SDT / 传统 `<w:ffData>`）**、187 预设图形与编组、内嵌图表/ChartEx 与 SmartArt、OMML 公式与动态域 |
| **PPT 演示** | `.pptx` | ✅ 生产可用 | 母版/版式继承、187 种预设图形、渐变描边艺术字与单段文字特效、**12 大类无缓存 SmartArt 自动布局**（含辐射/维恩/时间轴/漏斗）、音视频封面标识、Linear-RGB 色彩、EMF/WMF/SVG |
| **Excel 表格** | `.xlsx`, `.xlsm` | ✅ 生产可用 | 百万行 SoA 网格、**160+ Excel 365 与金融/统计公式**（`VSTACK`, `HSTACK`, `XLOOKUP`, `FILTER`, `XNPV`, `XIRR`, `MIRR`, `CUMIPMT`, `PEARSON`, `NORM.S.INV` 等）与溢出、**跨 Sheet 依赖图增量重算（`DependencyGraph`）**、**结构化表格计算列自动填充**、ChartEx 实时水合、多级透视表、打印页眉页脚码与虚拟视口 |
| **原生图表** | `c:` & `cx:` | ✅ 三端共享 | 柱/条/折线/面积/饼/**3D 透视挤出（`bar3D`/`pie3D`/`area3D`/`line3D`）**/**气泡图、OHLC 股价图、3D/2D 曲面图**/散点/雷达/双轴组合、ChartEx（瀑布/漏斗/树状/旭日/箱线/帕累托）、趋势线（公式与 `R²`）及 X/Y 误差线 |
| **文本数据** | `.csv`, `.tsv` | ✅ 生产可用 | `chardetng` 自动识别 UTF-8 / GBK 编码并流式装载进表格引擎 |
| **加密文档** | OOXML + `.doc`/`.xls`/`.ppt` | ✅ 生产可用 | 纯 Rust MS-OFFCRYPTO Standard / Agile AES（OOXML）与 Standard MD5 RC4 / CryptoAPI SHA-1 RC4（`.doc`/`.xls`/`.ppt`）加密文档解密（`from_bytes_with_password`） |
| **WPS 格式** | `.wps`, `.et`, `.dps` | ✅ 兼容支持 | 按魔数自动路由：新版 WPS OOXML 直走生产内核；旧版 OLE2 走纯 Rust 二进制解码器 |
| **旧版 Office** | `.doc`, `.xls`, `.ppt` | ✅ 兼容支持 | 纯 Rust CFBF/OLE2 解码器：WW8（字体表、PAPX/TAPX、SEPX 页边距、页眉页脚、PICF 图片、**内嵌 OLE MathType/图表**）、BIFF8（调色板、数字格式、公式、冻结窗格、Escher 图片）、PPT97–2003（母版背景、配色方案、30+ 图形、项目符号、图片与 **OLE 公式/图表**） |
| **RTF 与 ODF** | `.rtf`, `.odt`, `.ods`, `.odp` | ✅ 兼容支持 | 纯 Rust RTF 富文本（样式/GBK/Unicode/表格/`\pict` 插图）与 OpenDocument 1.2/1.3 文档/表格/演示前端，直连统一排版渲染管线 |

### 输出后端与能力边界

| 输出 / 边界 | 状态 | 说明 |
| --- | :---: | --- |
| **矢量 SVG** | ✅ 生产可用 | 单页/幻灯片独立矢量 SVG（自动内嵌图片）+ 表格虚拟滚动视口 SVG |
| **高清 PNG** | ✅ 生产可用 | 纯 Rust `tiny-skia` 软件光栅化（支持 `36–300 DPI`） |
| **矢量 PDF 1.7** | ✅ 生产可用 | 纯 Rust `pdf-writer` + **TrueType 字体子集化**（导出体积缩小 10×–20×）+ **`/Outlines` 书签目录树** + **可点击外部 URL 与文档内部 `#anchor` GoTo 跳转**，与 SVG/PNG 共享同一布局树 |
| **不支持 / 非目标** | — | 不解析 PDF/OFD 作为输入；不执行 `.xlsm` 中的 VBA 宏（仅渲染表格与公式）；不含在线协同编辑 |

---

## 安全与工程红线

- 全仓开启 `#![forbid(unsafe_code)]`
- 非测试代码严禁 `.unwrap()` / `.expect()` / `panic!()`
- 内建 ZIP 炸弹大小/膨胀比限制、XML 嵌套深度保护、路径穿越拦截与超大画布 OOM 熔断（`oxpage_model::limits`）

## 常见问题（FAQ）

### `oxpage` 能否替代 LibreOffice Headless 实现服务端文档预览与转 PDF？
可以。针对现代 OOXML（`.docx` / `.pptx` / `.xlsx` / `.xlsm`）、CSV/TSV、加密文档、WPS、RTF 与 ODF 预览/转 PDF 场景，`oxpage` 以单一纯 Rust 二进制或浏览器 WebAssembly 运行，典型解析排版仅 **2.7–4.4 ms**，无需部署 ~600 MB 的 `soffice --headless` 进程。详见 [oxpage vs LibreOffice 对比页](https://oxpage.cc/compare/libreoffice-alternative/)。

### 相比 OnlyOffice 社区版，`oxpage` 有没有 AGPL 传染风险？
完全零 AGPL/GPL 风险。`oxpage` 全仓采用 **MIT OR Apache-2.0** 双协议，可安全集成于闭源商业 SaaS、内网私有化与信创项目，无需重型多容器文档服务器，也无并发连接数限制。详见 [零 AGPL 替代 OnlyOffice 指南](https://oxpage.cc/compare/onlyoffice-alternative/)。

### 如何在 React、Vue 3、Svelte 或原生 HTML 中实现零后端纯前端 Office 预览？
执行 `npm install oxpage`，直接引入官方子路径：`oxpage/react`（`<OxPageViewer />` / `useOxPageDocument`）、`oxpage/vue`（`<OxPageViewer />` / `useOxPageDocument`）、`oxpage/svelte`（`createOxPageStore` / `use:oxpageViewer`）或 `oxpage/element`（`<oxpage-viewer>`）。详见 [前端集成指南](https://oxpage.cc/guides/frontend-office-preview/) 与 AI 知识库 [`llms.txt`](https://oxpage.cc/llms.txt) / [`llms-full.txt`](https://oxpage.cc/llms-full.txt)。

## 参与贡献与开源协议

- 欢迎提交 Issue 与 Pull Request，详见 [CONTRIBUTING.md](./CONTRIBUTING.md)、[ROADMAP.md](./ROADMAP.md)、[CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md) 与 [SECURITY.md](./SECURITY.md)。
- 采用 **[MIT](./LICENSE-MIT)** 与 **[Apache-2.0](./LICENSE-APACHE)** 双协议授权，可任选其一使用。
