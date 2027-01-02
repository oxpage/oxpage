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

<table>
  <thead>
    <tr>
      <th align="left" width="14%">维度</th>
      <th align="left" width="24%">oxpage（纯 Rust）</th>
      <th align="left" width="22%">LibreOffice</th>
      <th align="left" width="20%">OnlyOffice</th>
      <th align="left" width="20%">JS 解析器</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>开源协议</strong></td>
      <td><strong>MIT OR Apache-2.0</strong></td>
      <td>MPL-2.0 / LGPL</td>
      <td>AGPL-3.0（传染）</td>
      <td>BSD / 商业</td>
    </tr>
    <tr>
      <td><strong>运行依赖</strong></td>
      <td><strong>单二进制 / WASM</strong></td>
      <td>~600 MB + 守护进程</td>
      <td>多容器重型服务</td>
      <td>浏览器 / Node</td>
    </tr>
    <tr>
      <td><strong>解析耗时</strong></td>
      <td><strong>2.7 – 4.4 ms</strong></td>
      <td>800 – 2,500 ms</td>
      <td>300 – 1,200 ms</td>
      <td>快，无精确分页</td>
    </tr>
    <tr>
      <td><strong>前端 WASM</strong></td>
      <td><strong>SVG / PNG / 矢量 PDF</strong></td>
      <td>不支持</td>
      <td>需服务端</td>
      <td>HTML 近似展示</td>
    </tr>
    <tr>
      <td><strong>内存安全</strong></td>
      <td><code>#![forbid(unsafe_code)]</code></td>
      <td>C++（需沙箱）</td>
      <td>C++</td>
      <td>JS / TS</td>
    </tr>
    <tr>
      <td><strong>百万行表格</strong></td>
      <td><strong>列式 SoA + 亚毫秒视口</strong></td>
      <td>高内存易卡顿</td>
      <td>依赖大内存</td>
      <td>浏览器易 OOM</td>
    </tr>
  </tbody>
</table>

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

<table>
  <thead>
    <tr>
      <th align="left" width="15%">局限</th>
      <th align="left" width="46%">原因说明</th>
      <th align="left" width="39%">原生 Rust 服务端解法</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>字体沙箱</strong></td>
      <td>浏览器禁止静默读系统字体；仅桌面 Chrome/Edge 支持授权同步，手机端/Safari/Firefox 使用开源替代字。</td>
      <td>服务端直挂系统/企业原厂字库，全端 1:1 像素一致。</td>
    </tr>
    <tr>
      <td><strong>内存与包体</strong></td>
      <td>32 位单线程 WASM（~3.1 MB gzip），超 30–50 MB 大文档在移动端易卡顿或 OOM。</td>
      <td>服务端单进程 <code>≤ 200 MB</code> 内存，轻松处理百页大图。</td>
    </tr>
    <tr>
      <td><strong>防泄密限制</strong></td>
      <td>源文件字节需下发浏览器，打开 DevTools 即可另存原文件。</td>
      <td>服务端仅下发页面切片，支持防下载、动态水印与审计。</td>
    </tr>
    <tr>
      <td><strong>共享缓存</strong></td>
      <td>多人查看同一文档会在各自设备重复下载并解析。</td>
      <td>服务端解析一次并缓存切片，千人并发毫秒级复用。</td>
    </tr>
  </tbody>
</table>

---

## 可复现性能基准

在 Linux x86_64 环境下直接运行 `bash scripts/bench.sh` 实测（`target/release/oxpage`，`SharedFontManager` 复用字体缓存）：

<table>
  <thead>
    <tr>
      <th align="left" width="40%">测试样例</th>
      <th align="center" width="10%">页数</th>
      <th align="right" width="18%">解析排版</th>
      <th align="right" width="17%">PNG (150 DPI)</th>
      <th align="right" width="15%">矢量 PDF</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><code>quarterly-report.docx</code>（表格 + 排版）</td>
      <td align="center">1</td>
      <td align="right"><strong>4.07 ms</strong></td>
      <td align="right">19.43 ms</td>
      <td align="right">16.96 ms</td>
    </tr>
    <tr>
      <td><code>architecture-deck.pptx</code>（渐变 + 图形）</td>
      <td align="center">2</td>
      <td align="right"><strong>2.71–2.83 ms</strong></td>
      <td align="right">33.47 ms</td>
      <td align="right">17.58 ms</td>
    </tr>
    <tr>
      <td><code>financial-model.xlsx</code>（多表 + 公式）</td>
      <td align="center">3</td>
      <td align="right"><strong>3.62–4.40 ms</strong></td>
      <td align="right">37.10 ms</td>
      <td align="right">16.39 ms</td>
    </tr>
    <tr>
      <td><code>oxpage</code> WASM 包体（<code>wasm-release</code>）</td>
      <td align="center">—</td>
      <td align="right"><strong>~3.1 MB gzip</strong></td>
      <td align="right">4 格式 E2E <strong>140.5 ms</strong></td>
      <td align="right">—</td>
    </tr>
  </tbody>
</table>

---

## 格式与能力支持矩阵

### 支持的输入格式

<table>
  <thead>
    <tr>
      <th align="left" width="10%">类别</th>
      <th align="left" width="19%">扩展名</th>
      <th align="center" width="13%">状态</th>
      <th align="left" width="58%">核心能力</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>Word</strong></td>
      <td><code>.docx</code></td>
      <td align="center">✅ 生产</td>
      <td>样式继承、CJK 禁则与方正字库、竖排、水印、跨页表、复选框、流式首屏、<code>OMML</code> 公式、内嵌图表与 SmartArt</td>
    </tr>
    <tr>
      <td><strong>PPT</strong></td>
      <td><code>.pptx</code></td>
      <td align="center">✅ 生产</td>
      <td>母版继承、187 预设图形、渐变描边艺术字、12 类无缓存 SmartArt 自动布局、音视频封面、EMF/WMF/SVG</td>
    </tr>
    <tr>
      <td><strong>Excel</strong></td>
      <td><code>.xlsx</code> <code>.xlsm</code></td>
      <td align="center">✅ 生产</td>
      <td>百万行 SoA 网格、160+ 公式与溢出、跨表依赖图增量重算、结构化表格计算列、多级透视表与虚拟视口</td>
    </tr>
    <tr>
      <td><strong>图表</strong></td>
      <td><code>c:</code> <code>cx:</code></td>
      <td align="center">✅ 共享</td>
      <td>柱/条/折/面/饼/3D 透视/气泡/股价/曲面/雷达/双轴 + ChartEx 6 类现代图 + 趋势线（<code>R²</code>）与误差线</td>
    </tr>
    <tr>
      <td><strong>文本</strong></td>
      <td><code>.csv</code> <code>.tsv</code></td>
      <td align="center">✅ 生产</td>
      <td><code>chardetng</code> 自动识别 UTF-8 / GBK 编码并流式装载</td>
    </tr>
    <tr>
      <td><strong>加密</strong></td>
      <td>OOXML / 旧版</td>
      <td align="center">✅ 生产</td>
      <td>纯 Rust Standard/Agile AES（OOXML）与 MD5/SHA-1 RC4（<code>.doc</code>/<code>.xls</code>/<code>.ppt</code>）本地密码解密</td>
    </tr>
    <tr>
      <td><strong>WPS</strong></td>
      <td><code>.wps</code> <code>.et</code> <code>.dps</code></td>
      <td align="center">✅ 兼容</td>
      <td>魔数自动路由 OOXML / OLE2 双容器，原生解析 WPS 表格 <code>=DISPIMG()</code> 单元格嵌图与中文公文版式</td>
    </tr>
    <tr>
      <td><strong>旧版</strong></td>
      <td><code>.doc</code> <code>.xls</code> <code>.ppt</code></td>
      <td align="center">✅ 兼容</td>
      <td>纯 Rust OLE2 解码（WW8 / BIFF8 / PPT97–2003），支持样式、表格、公式、图片与内嵌 OLE 公式/图表</td>
    </tr>
    <tr>
      <td><strong>开放</strong></td>
      <td><code>.rtf</code> <code>.odt</code> <code>.ods</code> <code>.odp</code></td>
      <td align="center">✅ 兼容</td>
      <td>纯 Rust RTF 富文本（GBK/Unicode/表格/插图）与 OpenDocument 1.2/1.3 文档/表格/演示前端</td>
    </tr>
  </tbody>
</table>

### 输出后端与能力边界

<table>
  <thead>
    <tr>
      <th align="left" width="17%">输出 / 边界</th>
      <th align="center" width="13%">状态</th>
      <th align="left" width="70%">说明</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td><strong>矢量 SVG</strong></td>
      <td align="center">✅ 生产</td>
      <td>单页独立矢量 SVG（自动内嵌图片）+ 表格虚拟滚动视口与划词文字层</td>
    </tr>
    <tr>
      <td><strong>高清 PNG</strong></td>
      <td align="center">✅ 生产</td>
      <td>纯 Rust <code>tiny-skia</code> 软件光栅化（支持 <code>36–300 DPI</code>）</td>
    </tr>
    <tr>
      <td><strong>矢量 PDF 1.7</strong></td>
      <td align="center">✅ 生产</td>
      <td>纯 Rust <code>pdf-writer</code>、TrueType 字体子集化、<code>/Outlines</code> 书签目录、外链 URL 与 <code>#anchor</code> 内链跳转</td>
    </tr>
    <tr>
      <td><strong>非目标</strong></td>
      <td align="center">—</td>
      <td>不解析 PDF/OFD 输入；不执行 <code>.xlsm</code> VBA 宏；不含在线协同编辑</td>
    </tr>
  </tbody>
</table>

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
