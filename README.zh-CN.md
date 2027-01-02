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
  <img src="https://img.shields.io/badge/wasm-3.1%20MB%20gzipped-8b5cf6.svg" alt="WASM 3.1 MB gzipped" />
  <img src="https://img.shields.io/badge/AGPL-zero-0f172a.svg" alt="零 AGPL" />
</p>

**oxpage** 是一个纯 Rust、内存安全、零 AGPL 依赖的跨平台 Office 文档排版与渲染引擎。无需安装 LibreOffice、无需无头浏览器，单二进制或浏览器 WebAssembly 即可将主流办公文档高保真渲染为 **SVG、PNG（`tiny-skia`）与纯 Rust 矢量 PDF 1.7**。**在线演示与文档：** [https://oxpage.cc/zh-CN/](https://oxpage.cc/zh-CN/)

> **支持格式一览（`v0.9.1` 输入 → 输出）**
> - **OOXML 与数据**：`.docx` · `.pptx` · `.xlsx` · `.xlsm` · `.csv` · `.tsv`（UTF-8 / GBK 自动识别）· 加密 Office（AES / RC4）
> - **WPS / 旧版 / 开放格式**：`.wps` · `.et` · `.dps`（OOXML / OLE2 双容器 + `DISPIMG` 嵌图）· `.doc` · `.xls` · `.ppt` · `.rtf` · `.odt` · `.ods` · `.odp`
> - **统一输出**：**SVG** · **PNG**（`tiny-skia`，36–300 DPI）· **矢量 PDF 1.7**（字体子集化、`/Outlines` 书签、外链与 `#anchor` 内链）· 流式首屏与虚拟视口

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

| 维度 | **oxpage（纯 Rust）** | LibreOffice Headless | OnlyOffice Docs | JS 解析器 |
| :--- | :--- | :--- | :--- | :--- |
| **开源协议** | **MIT OR Apache-2.0** | MPL-2.0 / LGPL | AGPL-3.0（传染） | BSD / 商业 |
| **运行依赖** | **单二进制 / WASM** | ~600 MB + 进程守护 | 多容器重型服务 | 浏览器 / Node |
| **解析耗时** | **2.7 – 4.4 ms** | 800 – 2,500 ms | 300 – 1,200 ms | 快，无精确分页 |
| **前端 WASM** | **SVG / PNG / 矢量 PDF** | 不支持 | 需服务端 | HTML 近似展示 |
| **内存安全** | **`#![forbid(unsafe_code)]`** | C++（需沙箱） | C++ | JS / TS |
| **百万行表格** | **列式 SoA + 亚毫秒视口** | 高内存易卡顿 | 依赖大内存 | 浏览器易 OOM |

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

| 局限 | 原因说明 | 原生 Rust 服务端解法 |
| :--- | :--- | :--- |
| **字体沙箱** | 浏览器禁止静默读系统字体；仅桌面 Chrome/Edge 支持授权同步，手机端/Safari/Firefox 使用开源替代字。 | 服务端直挂系统/企业原厂字库，全端 1:1 像素一致。 |
| **内存与包体** | 32 位单线程 WASM（~3.1 MB gzip），超 30–50 MB 大文档在移动端易卡顿或 OOM。 | 服务端单进程 `≤ 200 MB` 内存，轻松处理百页大图。 |
| **防泄密限制** | 源文件字节需下发浏览器，打开 DevTools 即可另存原文件。 | 服务端仅下发页面切片，支持防下载、动态水印与审计。 |
| **共享缓存** | 多人查看同一文档会在各自设备重复下载并解析。 | 服务端解析一次并缓存切片，千人并发毫秒级复用。 |

---

## 可复现性能基准

在 Linux x86_64 环境下直接运行 `bash scripts/bench.sh` 实测（`target/release/oxpage`，`SharedFontManager` 复用字体缓存）：

| 测试样例 | 页数 | 解析 + 排版 | 150 DPI PNG 导出 | 纯 Rust 矢量 PDF 导出 |
| --- | ---: | ---: | ---: | ---: |
| `quarterly-report.docx`（表格 + 提示块 + 排版） | 1 | **4.07 ms** | 19.43 ms | 16.96 ms |
| `architecture-deck.pptx`（渐变 + 预设图形） | 2 | **2.71 – 2.83 ms** | 33.47 ms | 17.58 ms |
| `financial-model.xlsx`（多 Sheet + 实时 `SUM` 公式） | 3 | **3.62 – 4.40 ms** | 37.10 ms | 16.39 ms |
| `oxpage` 体积（`wasm-release`） | — | **~3.1 MB gzip** | 四格式全量 E2E **140.5 ms** | — |

---

## 格式与能力支持矩阵

### 支持的输入格式

| 类别 | 扩展名 | 状态 | 核心能力 |
| :--- | :--- | :---: | :--- |
| **Word** | `.docx` | ✅ 生产 | 样式继承、CJK 禁则与方正字库、竖排、水印、跨页表、复选框、流式首屏、`OMML` 公式、内嵌图表与 SmartArt |
| **PPT** | `.pptx` | ✅ 生产 | 母版继承、187 预设图形、渐变描边艺术字、12 类无缓存 SmartArt 自动布局、音视频封面、EMF/WMF/SVG |
| **Excel** | `.xlsx` `.xlsm` | ✅ 生产 | 百万行 SoA 网格、160+ 公式与溢出、跨表依赖图增量重算、结构化表格计算列、多级透视表与虚拟视口 |
| **图表** | `c:` `cx:` | ✅ 共享 | 柱/条/折/面/饼/3D 透视/气泡/股价/曲面/雷达/双轴 + ChartEx 6 类现代图 + 趋势线（`R²`）与误差线 |
| **文本** | `.csv` `.tsv` | ✅ 生产 | `chardetng` 自动识别 UTF-8 / GBK 编码并流式装载 |
| **加密** | OOXML / 旧版 | ✅ 生产 | 纯 Rust Standard/Agile AES（OOXML）与 MD5/SHA-1 RC4（`.doc`/`.xls`/`.ppt`）本地密码解密 |
| **WPS** | `.wps` `.et` `.dps` | ✅ 兼容 | 魔数自动路由 OOXML / OLE2 双容器，原生解析 WPS 表格 `=DISPIMG()` 单元格嵌图与中文公文版式 |
| **旧版** | `.doc` `.xls` `.ppt` | ✅ 兼容 | 纯 Rust OLE2 解码（WW8 / BIFF8 / PPT97–2003），支持样式、表格、公式、图片与内嵌 OLE 公式/图表 |
| **开放** | `.rtf` `.odt` `.ods` `.odp` | ✅ 兼容 | 纯 Rust RTF 富文本（GBK/Unicode/表格/插图）与 OpenDocument 1.2/1.3 文档/表格/演示前端 |

### 输出后端与能力边界

| 输出 / 边界 | 状态 | 说明 |
| :--- | :---: | :--- |
| **矢量 SVG** | ✅ 生产 | 单页独立矢量 SVG（自动内嵌图片）+ 表格虚拟滚动视口与划词文字层 |
| **高清 PNG** | ✅ 生产 | 纯 Rust `tiny-skia` 软件光栅化（支持 `36–300 DPI`） |
| **矢量 PDF 1.7** | ✅ 生产 | 纯 Rust `pdf-writer`、TrueType 字体子集化、`/Outlines` 书签目录、外链 URL 与 `#anchor` 内链跳转 |
| **非目标** | — | 不解析 PDF/OFD 输入；不执行 `.xlsm` VBA 宏；不含在线协同编辑 |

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

### 如何在 React、Vue 3、Svelte 或原生 HTML 中实现零后端纯前端 Office / WPS 预览？
执行 `npm install oxpage`，直接引入官方子路径：`oxpage/react`（`<OxPageViewer />` / `useOxPageDocument`）、`oxpage/vue`（`<OxPageViewer />` / `useOxPageDocument`）、`oxpage/svelte`（`createOxPageStore` / `use:oxpageViewer`）或 `oxpage/element`（`<oxpage-viewer>`）。详见 [前端集成指南](https://oxpage.cc/guides/frontend-office-preview/)、[WPS 在线预览指南](https://oxpage.cc/guides/wps-preview/) 与 AI 知识库 [`llms.txt`](https://oxpage.cc/llms.txt) / [`llms-full.txt`](https://oxpage.cc/llms-full.txt)。

### 是否支持金山 WPS 文件（`.wps` / `.et` / `.dps`）及 `=DISPIMG()` 单元格嵌图？
支持。`oxpage` 按文件魔数自动路由新版 OOXML 与旧版 OLE2 结构的 `.wps` / `.et` / `.dps`，原生解析 WPS 表格 `=DISPIMG()` 单元格嵌图与 GB/T 9704 中文公文版式，无需安装 WPS 客户端或购买 WPS WebOffice 商业授权。详见 [WPS 文档在线预览指南](https://oxpage.cc/guides/wps-preview/)。

## 参与贡献与开源协议

- 欢迎提交 Issue 与 Pull Request，详见 [CONTRIBUTING.md](./CONTRIBUTING.md)、[ROADMAP.md](./ROADMAP.md)、[CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md) 与 [SECURITY.md](./SECURITY.md)。
- 采用 **[MIT](./LICENSE-MIT)** 与 **[Apache-2.0](./LICENSE-APACHE)** 双协议授权，可任选其一使用。
