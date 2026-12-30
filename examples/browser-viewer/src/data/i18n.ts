import { isZhCnPathname } from "@/lib/assets";

export type Lang = "en" | "zh";

export function detectInitialLang(): Lang {
  if (typeof window === "undefined") return "en";
  if (isZhCnPathname(window.location.pathname)) return "zh";
  const q = new URLSearchParams(window.location.search).get("lang");
  if (q === "zh" || q === "zh-CN" || q === "zh-cn") return "zh";
  if (q === "en" || q === "en-US") return "en";
  try {
    const saved = localStorage.getItem("oxpage_lang");
    if (saved === "zh" || saved === "en") return saved;
  } catch {
    // ignore restricted storage
  }
  return (navigator.language || "").toLowerCase().startsWith("zh") ? "zh" : "en";
}

export const UI_COPY = {
  en: {
    pageTitle: "oxpage — Pure-Rust Office Document Rendering Engine (DOCX, PPTX, XLSX → SVG, PNG, PDF)",
    pageDescription:
      "Zero-AGPL, pure-Rust Office document layout & rendering engine in WebAssembly. Preview DOCX, PPTX, XLSX, XLSM, CSV, TSV, WPS & legacy Office and export vector PDF directly in the browser.",
    showcaseTitle: "oxpage Showcase — Live Rendered DOCX, PPTX, XLSX & CSV Templates",
    docsTitle: "oxpage Developer Docs — Rust, CLI, WebAssembly SDK & Supported Formats",
    enterpriseTitle: "oxpage Enterprise & Offline Deployment — Client-Side WASM vs. Private Server",
    brandTag: "Pure Rust · WASM",
    playground: "Playground",
    showcase: "Showcase",
    docs: "Docs",
    enterprise: "Enterprise / Offline",
    downloadSample: "Download Source",
    openFile: "Open Local File",
    exportPdf: "Export Vector PDF",
    livePreview: "Live Preview",
    integrationCode: "Integration Code",
    pages: "Pages",
    viewport: "Viewport",
    fonts: "Fonts",
    fontTitle: "Load local TTF/OTF/TTC fonts into WebAssembly",
    systemFonts: "Sync OS Fonts",
    systemFontsSyncing: "Syncing OS Fonts...",
    systemFontsDone: (n: number) => (n > 0 ? `OS Fonts (${n})` : "OS Fonts Synced"),
    systemFontsTitle: "Grant one-click Chrome/Edge Local Font Access to use your OS Microsoft YaHei, SimSun, Calibri, MS PGothic & PingFang locally (zero upload)",
    systemFontsSyncedTip: (families: string[]) =>
      families.length > 0
        ? `Synced native OS fonts (zero upload): ${families.join(", ")}`
        : "Native OS fonts synced locally (zero upload).",
    bannerPromptTitle: "1:1 Desktop Typography:",
    bannerPromptDesc:
      "Using open-source fallback fonts. Sync your OS fonts (Microsoft YaHei, SimSun, Calibri…) locally with zero upload.",
    bannerPromptBtn: "Sync OS Fonts",
    bannerManualBtn: "Load .ttf/.otf",
    bannerFallbackTitle: "Browser Font Sandbox:",
    bannerFallbackDesc:
      "Import local .ttf/.otf fonts if your file uses proprietary Microsoft YaHei or SimSun.",
    bannerDeniedDesc:
      "OS font permission was not granted. You can re-enable it in the browser address bar or manually import .ttf/.otf font files.",
    bannerEmptyDesc:
      "No matching Office system fonts were returned by this browser/OS. Already using the 14 built-in open-source fonts — or load .ttf/.otf files manually.",
    bannerSyncedDesc: (n: number, families: string[]) =>
      `Synced ${n} native OS font families (${families.slice(0, 4).join(", ")}${families.length > 4 ? "…" : ""}) and re-laid out your document locally.`,
    dismiss: "Dismiss",
    coachBadge: "1:1 Typography Tip",
    coachBody:
      "Browsers hide OS fonts by default. Click here once to sync Microsoft YaHei, SimSun, MS PGothic & Calibri locally — zero server upload.",
    coachSyncNow: "Sync Now",
    coachGotIt: "Got it",
    guideBadge: "High-Fidelity Font Guide · 1-Time Setup",
    guideTitle: "Enable OS System Fonts for 1:1 Desktop Fidelity",
    guideFallbackTitle: "Browser Font Sandbox — Load Local Fonts for Exact Layout",
    guideFilePrefix: "Opened local file:",
    guidePoint1Title: "Match Native Office / CJK / Japanese Fonts",
    guidePoint1Desc:
      "Uses Microsoft YaHei, SimSun, KaiTi, Calibri, MS PGothic & PingFang already installed on your computer to eliminate line-wrap drift or symbol overlap.",
    guidePoint2Title: "100% Local in Browser — Zero Server Upload",
    guidePoint2Desc:
      "Reads font bytes directly into your local WebAssembly sandbox via the standard browser API. Nothing ever leaves your device.",
    guidePoint3Title: "One-Click Setup, Automatic Next Time",
    guidePoint3Desc:
      "Grant once and future visits sync automatically in the background without asking again.",
    guidePrimaryBtn: "Allow & Sync OS Fonts Now",
    guideSyncingBtn: "Syncing OS Fonts & Re-rendering...",
    guideManualBtn: "Import .ttf / .otf Manually",
    guideSkipBtn: "Continue with Open-Source Fonts",
    guideDontShowAgain: "Don't show automatically next time",
    guideReopenHint: "Always available in toolbar",
    pngLabel: "PNG",
    fullscreen: "Fullscreen",
    exitFullscreen: "Exit Fullscreen",
    initLoading: "Initializing pure-Rust WebAssembly engine...",
    parsing: (f: string) => `Parsing ${f}...`,
    parseFailed: (f: string, m: string) => `Failed to open ${f}: ${m}`,
    speedBoth: (o: string, r: string) => `${o} ms parse · ${r} ms SVG`,
    speedRender: (r: string) => `${r} ms SVG`,
    sheetWord: (n: number) => `Sheet ${n}`,
    slideWord: (n: number) => `Slide ${n}`,
    pageWord: (n: number) => `Page ${n}`,
    localDesc: "Rendered locally inside your browser WebAssembly sandbox — zero server upload.",
    fmtProduction: "Production",
    fmtPreview: "Preview",
    fmtOutput: "Output",
    fmtMatrixLink: "Full Format Matrix",
    fmtDropHint: "Drag & drop any supported file above to test locally",
    stripTitle: "Generated Templates — 1-Click Online Preview",
    stripSubtitle: "All 7 generated DOCX / PPTX / XLSX / CSV templates ready for instant client-side preview.",
    stripViewAll: "All Showcase Cards",
    scBadge: "Zero-Backend WebAssembly Sandbox · Live Rendered Templates",
    scTitle: "oxpage Interactive Showcase",
    scSub:
      "Every thumbnail is rendered directly by oxpage. Launch any template in the live WebAssembly Playground or download the original OOXML/CSV file.",
    allCat: "All Samples",
    catZh: "Chinese Templates",
    catEn: "English Templates",
    catPptx: "Slides · PPTX",
    catXlsx: "Sheets · XLSX",
    catDocx: "Docs · DOCX",
    catCsv: "Data · CSV",
    catGroupFormat: "By Format",
    catGroupEdition: "By Edition",
    btnPreview: "Live Preview",
    btnDownload: "Download",
    tocTitle: "On This Page",
    tocCardTitle: "Try in Browser Now",
    tocCardBody: "Open any DOCX, PPTX, XLSX, or CSV right inside the zero-backend WASM Playground.",
    tocCardBtn: "Open Playground",
    copy: "Copy",
    copied: "Copied",
    footerCopy: "Pure-Rust, Zero-AGPL Office Document Engine · MIT OR Apache-2.0",
    dropTitle: "Drop any Office document to render locally",
    dropSub: "DOCX · PPTX · XLSX · CSV · DOC · XLS · PPT — 100% client-side WebAssembly",
    notesTitle: "Browser Sandbox Notes — Why Local Files May Differ Slightly",
    noteFontTitle: "1. Built-in Open-Source Suite & OS Font Sync",
    noteFontBody:
      "Browsers block silent access to OS fonts for privacy. This demo preloads 14 open-source Office/Math/CJK fonts (Carlito, Caladea, Liberation, STIX Two Math, DejaVu, IPAPGothic, IPAPMincho, DroidSansFallback). For 100% native Microsoft YaHei / SimSun / MS PGothic fidelity, sync OS fonts in Chrome/Edge or load local files.",
    noteFontAction: "Load local .ttf/.otf",
    noteSystemFontAction: "Sync OS system fonts (Chrome/Edge)",
    noteSvgTitle: "2. SVG Canvas vs. Pixel-Exact PNG / PDF",
    noteSvgBody:
      "Live preview renders lightweight vector SVG in sub-millisecond time. For pixel-identical raster output matching server deployments, use PNG or Export Vector PDF (Rust/CLI server deployments automatically discover full system fonts).",
    noteCompatTitle: "3. Legacy & Advanced Document Features",
    noteCompatBody:
      "Legacy formats (.doc, .xls, .ppt, .wps, .et, .dps) are in preview compatibility mode. Complex animations, VBA macros, advanced SmartArt effects, or DRM-encrypted files may differ from desktop Office.",
    entCardBadge: "Client-Side WASM · Self-Hosted Architecture",
    entCardTitle: "Running in Browser WebAssembly Sandbox (Zero Backend)",
    entCardDesc:
      "All parsing and rendering above run locally in WebAssembly. For self-hosted intranet deployments requiring server-mounted OS fonts (1:1 across devices), WPS-friendly PDF/OFD/CAD, PPTX animation playback, or Univer editing, see the architecture comparison.",
    entCardPoints: [
      "Zero AGPL · ≤ 200 MB RAM per Rust worker",
      "Server OS fonts (1:1) · WPS-friendly · PDF / OFD / CAD / PPTX animations",
      "Air-gapped Docker (x86_64 & ARM64) · OpenAPI REST + Viewer SDK",
    ],
    entCardCta: "Architecture & Private Deployment",
  },
  zh: {
    pageTitle: "oxpage — 纯 Rust 跨平台 Office 文档渲染引擎（DOCX / PPTX / XLSX → SVG / PNG / 矢量 PDF）",
    pageDescription:
      "纯 Rust、零 AGPL 开源 Office 文档排版与渲染引擎：无需 LibreOffice，支持服务端原生及 100% 浏览器 WebAssembly 离线预览 DOCX、PPTX、XLSX、XLSM、CSV、WPS 及旧版 Office，并导出 SVG、PNG 与矢量 PDF 1.7。",
    showcaseTitle: "oxpage 案例展示 — 双语 DOCX / PPTX / XLSX / CSV 在线预览模板",
    docsTitle: "oxpage 开发文档 — Rust / CLI / 浏览器 WASM SDK 与支持格式清单",
    enterpriseTitle: "oxpage 企业离线与私有化方案 — 纯前端 WASM vs. 私有化服务端对比",
    brandTag: "纯 Rust · WASM",
    playground: "在线演示",
    showcase: "案例展示",
    docs: "开发文档",
    enterprise: "企业离线版",
    downloadSample: "下载源文件",
    openFile: "打开本地文件",
    exportPdf: "导出矢量 PDF",
    livePreview: "在线预览",
    integrationCode: "集成代码",
    pages: "打印分页",
    viewport: "虚拟视口",
    fonts: "加载字体",
    fontTitle: "向 WebAssembly 沙箱手动注入本地 TTF/OTF/TTC 字体",
    systemFonts: "同步系统字体",
    systemFontsSyncing: "正在同步系统字体...",
    systemFontsDone: (n: number) => (n > 0 ? `已同步系统字体 (${n})` : "已同步系统字体"),
    systemFontsTitle: "通过 Chrome/Edge 原生 Local Font Access 接口一键授权读取本机自带的微软雅黑、宋体、楷体、Calibri、MS PGothic 等原厂字体（全程本地，零上传）",
    systemFontsSyncedTip: (families: string[]) =>
      families.length > 0
        ? `已本地同步原厂系统字体（零上传）：${families.join("、")}`
        : "已本地同步系统字体（零上传）。",
    bannerPromptTitle: "本地文档高保真提示：",
    bannerPromptDesc:
      "当前使用开源替代字体，同步本机微软雅黑 / 宋体 / 日文字体可获 1:1 排版（本地零上传）。",
    bannerPromptBtn: "一键同步本机字体",
    bannerManualBtn: "手动导入 .ttf/.otf",
    bannerFallbackTitle: "浏览器字体沙箱：",
    bannerFallbackDesc:
      "如文档使用微软雅黑 / 宋体等专有字体出现折行偏差，可手动导入 .ttf/.otf 即时重排。",
    bannerDeniedDesc:
      "未获取系统字体权限（可在地址栏左侧重新开启），您也可以直接点击右侧按钮手动导入 .ttf/.otf 字体文件。",
    bannerEmptyDesc:
      "当前浏览器或系统未返回可匹配的 Office 字体，已自动使用内置 14 个开源字体；您也可以点击右侧手动导入 .ttf/.otf 文件。",
    bannerSyncedDesc: (n: number, families: string[]) =>
      `已本地同步 ${n} 组本机原厂字体（${families.slice(0, 4).join("、")}${families.length > 4 ? " 等" : ""}）并完成精确重排。`,
    dismiss: "关闭提示",
    coachBadge: "高保真排版引导",
    coachBody:
      "浏览器默认无法读取系统字体。点这里一键同步本机微软雅黑 / 宋体 / 楷体 / 日文字体，告别折行错位（全程本地零上传）。",
    coachSyncNow: "立即同步",
    coachGotIt: "知道了",
    guideBadge: "高保真字体引导 · 仅需设置一次",
    guideTitle: "启用本机系统字体，获得 1:1 桌面级排版",
    guideFallbackTitle: "浏览器字体沙箱提示 — 导入本机字体获得精确排版",
    guideFilePrefix: "正在预览本地文档：",
    guidePoint1Title: "自动匹配电脑自带的原厂字体",
    guidePoint1Desc:
      "直接调用您系统里的微软雅黑、宋体、黑体、楷体、Calibri、MS PGothic 等字体，消除缺字引起的折行偏移与符号重叠。",
    guidePoint2Title: "100% 本地浏览器内运行，零上传",
    guidePoint2Desc:
      "通过 Chrome / Edge 原生接口将字体字节送入本地 WebAssembly 沙箱，文档与字体均不会离开您的设备。",
    guidePoint3Title: "仅需授权一次，下次自动生效",
    guidePoint3Desc:
      "本次同意后，后续再次打开演示站将自动静默同步，无需重复点击。",
    guidePrimaryBtn: "一键授权并同步本机系统字体",
    guideSyncingBtn: "正在同步本机字体并即时重排...",
    guideManualBtn: "手动导入 .ttf / .otf",
    guideSkipBtn: "暂不启用，继续预览",
    guideDontShowAgain: "下次打开本地文件不再自动弹出",
    guideReopenHint: "随时可在工具栏点击开启",
    pngLabel: "PNG",
    fullscreen: "全屏",
    exitFullscreen: "退出全屏",
    initLoading: "正在初始化纯 Rust WebAssembly 引擎...",
    parsing: (f: string) => `正在解析 ${f}...`,
    parseFailed: (f: string, m: string) => `无法打开 ${f}：${m}`,
    speedBoth: (o: string, r: string) => `解析 ${o} ms · SVG ${r} ms`,
    speedRender: (r: string) => `SVG ${r} ms`,
    sheetWord: (n: number) => `工作表 ${n}`,
    slideWord: (n: number) => `第 ${n} 页`,
    pageWord: (n: number) => `第 ${n} 页`,
    localDesc: "本地文件已在浏览器 WebAssembly 沙箱内完成离线解析与渲染，零上传。",
    fmtProduction: "生产支持",
    fmtPreview: "预览兼容",
    fmtOutput: "输出格式",
    fmtMatrixLink: "查看完整格式矩阵",
    fmtDropHint: "拖放任意支持格式的本地文件即可离线渲染",
    stripTitle: "已生成的双语样例文件 — 一键切换在线预览",
    stripSubtitle: "全部 7 个自动生成的 DOCX / PPTX / XLSX / CSV 模板，均支持浏览器零后端实时预览。",
    stripViewAll: "查看全部案例",
    scBadge: "零后端浏览器 WebAssembly 沙箱 · 实时渲染演示模板",
    scTitle: "oxpage 交互案例展示",
    scSub:
      "每张缩略图均由 oxpage 引擎实时渲染生成，点击「在线预览」即刻在浏览器内交互查看并检阅代码，或直接下载源模板文件。",
    allCat: "全部示例",
    catZh: "中文模板",
    catEn: "英文模板",
    catPptx: "演示幻灯片 · PPTX",
    catXlsx: "电子表格 · XLSX",
    catDocx: "文字白皮书 · DOCX",
    catCsv: "流式数据 · CSV",
    catGroupFormat: "按格式筛选",
    catGroupEdition: "按语言版本",
    btnPreview: "在线预览",
    btnDownload: "下载",
    tocTitle: "本页目录",
    tocCardTitle: "零后端在线实测",
    tocCardBody: "直接打开内置样例或拖放本地 DOCX / PPTX / XLSX 文件体验毫秒级渲染。",
    tocCardBtn: "进入在线演示",
    copy: "复制",
    copied: "已复制",
    footerCopy: "纯 Rust 零 AGPL 开源办公文档引擎 · MIT OR Apache-2.0",
    dropTitle: "松开鼠标即可在浏览器本地渲染",
    dropSub: "支持 DOCX · PPTX · XLSX · CSV · DOC · XLS · PPT — 全程 WebAssembly 零上传",
    notesTitle: "浏览器沙箱说明 — 本地文档排版可能产生差异的常见原因",
    noteFontTitle: "1. 浏览器字体沙箱与系统字体授权（最常见）",
    noteFontBody:
      "浏览器出于隐私保护禁止静默读取系统字体目录。演示站已内置 14 个开源 Office/数学/中日文字体（Carlito、Caladea、Liberation、STIX Two Math、DejaVu、IPAPGothic/Mincho、DroidSansFallback）。如需 100% 原厂微软雅黑/宋体/MS PGothic 效果，可在 Chrome/Edge 一键授权同步本机系统字体，或手动加载字体文件。",
    noteFontAction: "手动加载 .ttf/.otf",
    noteSystemFontAction: "一键同步本机系统字体（Chrome/Edge）",
    noteSvgTitle: "2. SVG 矢量预览与 PNG / PDF 像素级渲染",
    noteSvgBody:
      "画布默认采用轻量级 SVG 实时预览（亚毫秒响应）；如需与服务端一致的像素级字形校验，可直接点击工具栏 PNG 或导出矢量 PDF（服务端 Rust / CLI 部署会自动读取完整系统字体库）。",
    noteCompatTitle: "3. 旧版格式与复杂特性边界",
    noteCompatBody:
      ".doc / .xls / .ppt / .wps / .et / .dps 当前为预览兼容模式；部分复杂动画、VBA 宏、高级 SmartArt 特效或加密 DRM 文档，呈现效果可能与桌面端原生 Office 存在差异。",
    entCardBadge: "纯前端 WASM · 私有化架构说明",
    entCardTitle: "当前演示运行在浏览器 WebAssembly 沙箱（零后端、零上传）",
    entCardDesc:
      "若业务需要内网私有化服务端部署——包括服务端原厂字体 1:1 渲染、WPS 友好、PDF/OFD/CAD 扩展、PPTX 动画放映、Univer 在线编辑与防泄密水印——可查阅架构对比与离线方案。",
    entCardPoints: [
      "零 AGPL 合规 · 单容器 ≤ 200 MB（对比 LibreOffice 降本 80%+）",
      "全端 1:1 原厂字体 · WPS 友好 · PPTX 动画放映 / PDF / OFD / CAD / Univer",
      "全离线 Docker（x86_64 & ARM64 信创）· OpenAPI REST + 前端 SDK",
    ],
    entCardCta: "查看架构对比与离线方案",
  },
} as const;
