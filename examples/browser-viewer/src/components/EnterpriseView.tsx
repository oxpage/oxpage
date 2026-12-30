import { useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowLeft,
  ArrowUpRight,
  BookOpenCheck,
  Briefcase,
  Building2,
  Check,
  CheckCircle2,
  Copy,
  Cpu,
  FileSpreadsheet,
  Gift,
  Headphones,
  Landmark,
  Layers,
  Mail,
  MessageCircle,
  PackageCheck,
  Server,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  WifiOff,
  Zap,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import type { Lang } from "@/data/i18n";
import { assetUrl } from "@/lib/assets";

interface EnterpriseViewProps {
  lang: Lang;
  onOpenPlayground: () => void;
}

const CONTACT_EMAIL = "ooxpage@gmail.com";

const COPY = {
  en: {
    badge: "Enterprise · Air-Gapped & Self-Hosted Solutions",
    title: "Zero-AGPL Pure-Rust Document Engine — From Browser WASM to Private Server",
    subtitle:
      "Replace memory-hungry LibreOffice clusters and AGPL-encumbered viewers with one pure-Rust kernel. Keep open-source WebAssembly for zero-backend privacy, or deploy our air-gapped server edition for 1:1 system fonts, PDF/OFD/CAD, Univer editing, and high concurrency.",
    heroCta: "Get Free Offline Trial & Sample Test",
    backToPlayground: "Back to Playground",
    kpis: [
      {
        icon: ShieldCheck,
        value: "Zero AGPL",
        label: "Clean Commercial Compliance",
        desc: "No OnlyOffice CE, MuPDF, or MinIO AGPL/GPL copyleft exposure.",
      },
      {
        icon: Zap,
        value: "≤ 200 MB",
        label: "Memory per Rust Worker",
        desc: "80%+ lower RAM footprint than LibreOffice / headless Chrome pools.",
      },
      {
        icon: WifiOff,
        value: "100% Air-Gapped",
        label: "Offline Intranet Package",
        desc: "Zero external network calls; supports Linux x86_64 & ARM64.",
      },
      {
        icon: Sparkles,
        value: "1:1 Pixel-Exact",
        label: "Every Browser & Mobile",
        desc: "Server-mounted OS/enterprise fonts — zero user permission prompts.",
      },
    ],
    compareTitle: "3-Way Architecture Comparison",
    compareSub:
      "Compare open-source browser WASM, traditional LibreOffice / AGPL stacks, and our Enterprise Offline Server edition.",
    colDim: "Dimension",
    colWasm: "Open-Source WASM",
    colWasmTag: "MIT / Apache-2.0",
    colLegacy: "LibreOffice / AGPL Stacks",
    colLegacyTag: "Legacy Approach",
    colEnt: "Enterprise Offline Edition",
    colEntTag: "Recommended · Self-Hosted",
    rows: [
      {
        dim: "License & Legal Risk",
        wasm: "MIT OR Apache-2.0, zero AGPL",
        legacy: "AGPL/GPL copyleft risk (OnlyOffice CE / MuPDF) or steep annual seat fees",
        ent: "100% zero-AGPL commercial license — audit-safe for enterprise & ISV delivery",
      },
      {
        dim: "Font Fidelity (1:1 Layout)",
        wasm: "14 bundled open-source fonts; Chrome/Edge 1-click OS font sync reaches 1:1",
        legacy: "Frequent font substitution drift across Linux containers; fragile font setup",
        ent: "Direct server mount of Windows / corporate font libraries — 1:1 on all devices out of the box",
      },
      {
        dim: "Memory & High Concurrency",
        wasm: "Client browser single-thread memory ceiling (best for files ≤ 50 MB)",
        legacy: "Heavy JVM/soffice processes (1–4 GB RAM each), zombie hangs under load",
        ent: "Pure-Rust native multi-core + Valkey/RustFS cache — parse once, serve thousands in ms",
      },
      {
        dim: "Cross-Device Consistency",
        wasm: "Real-time SVG canvas by default (tiny-skia pixel-exact on PNG/PDF export)",
        legacy: "Varies by headless browser / PDF.js client quirks",
        ent: "Unified server-side tiny-skia HD PNG & embedded-font vector PDF across PC & mobile",
      },
      {
        dim: "Formats & Online Editing",
        wasm: "DOCX, PPTX, XLSX, XLSM, CSV, TSV, WPS & legacy .doc/.xls/.ppt",
        legacy: "Requires gluing separate converters for PDF, OFD, CAD, and editing",
        ent: "Full Office + PDF (PDFium), OFD, CAD (DXF/DWG), archives/media & Univer editing",
      },
      {
        dim: "Air-Gapped & Architectures",
        wasm: "Pure client-side static bundle (zero backend)",
        legacy: "Complex OS dependencies, brittle offline installation on ARM64",
        ent: "Single offline Docker Compose bundle supporting Linux x86_64 & ARM64",
      },
      {
        dim: "Security & Anti-Leak",
        wasm: "Documents stay inside the user's browser (zero upload)",
        legacy: "Usually lacks built-in dynamic watermarks, anti-download, or burn-after-read",
        ent: "Intranet air-gapped isolation, dynamic watermarks, view-only anti-download & audit logs",
      },
    ],
    solutionsTitle: "4 Core Offline & Enterprise Capabilities",
    solutionsSub: "Modular offerings built on the same pure-Rust engine for intranet teams, SaaS platforms, and ISVs.",
    solutions: [
      {
        icon: Server,
        title: "Air-Gapped Private Server Deployment",
        desc: "One-command offline Docker Compose stack with full system fonts, PDF (PDFium) / OFD / CAD rendering, dynamic watermarks, anti-leak view modes, and Valkey/RustFS caching.",
        tags: ["1:1 System Fonts", "PDF / OFD / CAD", "Anti-Leak Watermarks", "High Concurrency"],
      },
      {
        icon: Layers,
        title: "Commercial Offline WASM SDK Customization",
        desc: "Zero-backend browser SDK tailored for commercial software: curated offline font packs, white-label UI customization, chunked loading, and large-file memory tuning.",
        tags: ["Offline Font Pack", "White-Label UI", "Large-File Tuning"],
      },
      {
        icon: FileSpreadsheet,
        title: "Collaborative Online Editing (Univer)",
        desc: "Integrated Univer spreadsheet & document editing with seamless preview-to-edit switching, role-based permissions, version snapshots, and save-back webhooks.",
        tags: ["Univer Editing", "Save-Back Webhook", "Version Snapshots"],
      },
      {
        icon: Headphones,
        title: "Private Deployment Support & Enterprise SLA",
        desc: "Direct architect support for air-gapped network rollout, real-world complex template fidelity tuning, custom format extensions, and SLA-backed response.",
        tags: ["Architect Support", "Template Tuning", "Enterprise SLA"],
      },
    ],
    industriesTitle: "Built for Real-World Production Scenarios",
    industriesSub: "Where teams replace LibreOffice, commercial cloud viewers, or AGPL dependencies.",
    industries: [
      {
        icon: Landmark,
        title: "Gov & Defense Intranets",
        desc: "100% air-gapped deployment, native OFD + PDF + Office preview, dynamic watermarks, and zero-AGPL compliance audits.",
      },
      {
        icon: Briefcase,
        title: "OA / ERP / Bidding Systems",
        desc: "Eliminate LibreOffice OOM crashes and queue bottlenecks under heavy concurrent tender, contract, and report traffic.",
      },
      {
        icon: ShieldAlert,
        title: "Finance & Legal Compliance",
        desc: "View-only anti-download/copy protection, burn-after-read links, pixel-exact typography, and full access audit trails.",
      },
      {
        icon: BookOpenCheck,
        title: "EdTech & Courseware Platforms",
        desc: "Crisp 1:1 rendering for dense math formulas, CJK/Japanese decks, and multi-slide PPTX across desktops and tablets.",
      },
    ],
    deliveryTitle: "Turnkey Deliverables & 3-Step Rollout",
    deliverySub: "Everything you need to evaluate, benchmark, and deploy inside an air-gapped network.",
    deliverablesHeading: "What You Receive",
    deliverables: [
      "Complete offline Docker Compose image bundle (zero internet required; RustFS / Valkey / PostgreSQL ready)",
      "Standard OpenAPI REST APIs + embeddable React / Vue / vanilla JS viewer SDK",
      "Native builds for Linux x86_64 & ARM64 (compatible with Kylin, UOS, Kunpeng & Phytium environments)",
      "One-step corporate font mount configuration & real-document benchmark toolkit",
    ],
    stepsHeading: "3-Step Zero-Risk Evaluation",
    steps: [
      {
        num: "01",
        title: "Free 3-Document Fidelity Test (24h)",
        desc: "Send us up to 3 of your trickiest internal files (DOCX/PPTX/XLSX/PDF/OFD) — we return 1:1 server-rendered comparison results.",
      },
      {
        num: "02",
        title: "7-Day Offline POC Trial Package",
        desc: "Receive a self-contained offline Docker evaluation bundle to stress-test directly inside your own intranet.",
      },
      {
        num: "03",
        title: "Production License & SLA Rollout",
        desc: "Formal commercial licensing or white-label SDK delivery with dedicated engineering onboarding and SLA support.",
      },
    ],
    contactBadge: "Zero-Form Direct Access · Fast Engineering Response",
    contactTitle: "Claim a Free Offline POC Trial & 3-Document Fidelity Benchmark",
    contactDesc:
      "Skip sales queues and contact our core engineers directly via email or WeChat. Send your toughest real-world templates and see 1:1 server rendering before committing.",
    contactPerks: [
      "Free 1:1 server rendering benchmark on up to 3 of your complex internal documents",
      "Ready-to-run offline Docker Compose evaluation bundle & architecture sheet",
      "Tailored pricing for intranet server licensing or commercial offline WASM SDK",
    ],
    emailLabel: "Core Engineering & Business Email",
    sendEmail: "Send Email",
    copyEmail: "Copy Email",
    copied: "Copied",
    githubLabel: "Open-Source Community",
    githubAction: "GitHub Repository",
    qrTitle: "WeChat Direct Consultation",
    qrCaption: "Scan with WeChat to claim the offline POC package or send test files",
    qrAlt: "WeChat QR code for oxpage enterprise and offline deployment consultation",
    mailSubject: "oxpage Offline POC Trial & 3-Document Benchmark Request",
  },
  zh: {
    badge: "企业级方案 · 离线与内网私有化部署",
    title: "零 AGPL 纯 Rust 文档引擎 —— 从浏览器 WASM 到内网私有化集群",
    subtitle:
      "一套纯 Rust 内核，告别吃内存易崩溃的 LibreOffice 集群与存在传染风险的 AGPL 方案。需要零后端成本可直接用开源 WASM 版；需要全端开箱 1:1 原厂字体、PDF/OFD/CAD、Univer 协同编辑与高并发防泄密，直接升级企业离线版。",
    heroCta: "免费领取离线评估包 & 代测文档",
    backToPlayground: "返回在线演示",
    kpis: [
      {
        icon: ShieldCheck,
        value: "零 AGPL",
        label: "商业与法务完全合规",
        desc: "彻底规避 OnlyOffice CE、MuPDF、MinIO 等开源协议传染红线。",
      },
      {
        icon: Zap,
        value: "≤ 200 MB",
        label: "单引擎容器超低内存",
        desc: "纯 Rust 原生并发，对比 LibreOffice 集群降本 80%+ 且无僵尸进程。",
      },
      {
        icon: WifiOff,
        value: "100% 断网",
        label: "内网全离线一键交付",
        desc: "零外网依赖，原生支持 Linux x86_64 与 ARM64 国产信创架构。",
      },
      {
        icon: Sparkles,
        value: "全端 1:1",
        label: "PC / 手机像素级一致",
        desc: "服务端直挂完整系统/企业字体库，访客免授权、开箱零排版偏差。",
      },
    ],
    compareTitle: "三方架构与还原度深度对比",
    compareSub:
      "横向对比开源纯前端 WASM、传统 LibreOffice / AGPL 方案与 oxpage 企业离线版，一图看懂选型边界。",
    colDim: "核心维度",
    colWasm: "开源纯前端 WASM",
    colWasmTag: "MIT / Apache-2.0",
    colLegacy: "传统 LibreOffice / AGPL 方案",
    colLegacyTag: "旧架构痛点",
    colEnt: "企业离线 / 私有化版",
    colEntTag: "推荐 · 内网可部署",
    rows: [
      {
        dim: "开源协议与法务合规",
        wasm: "MIT OR Apache-2.0，零 AGPL 风险",
        legacy: "存在 AGPL/GPL 传染风险（OnlyOffice CE / MuPDF）或高昂按年商业席位费",
        ent: "100% 零 AGPL 商业授权，安心用于政企交付、ISV 集成与闭源商业软件",
      },
      {
        dim: "字体还原度（最大差异）",
        wasm: "内置 14 个开源字体；Chrome/Edge 点一次「同步系统字体」可达 1:1",
        legacy: "Linux 容器缺字严重、行高折行经常漂移，字体维护成本极高",
        ent: "服务端直接挂载完整 Windows / 企业字体库，任意浏览器与手机开箱 1:1 原厂字形",
      },
      {
        dim: "内存开销与高并发能力",
        wasm: "受浏览器单线程与内存上限约束（建议单文件 ≤ 50 MB）",
        legacy: "单进程动辄 1–4 GB 内存，高并发下频繁超时、崩溃或残留僵尸进程",
        ent: "纯 Rust 原生多核并发 + Valkey/RustFS 缓存，一次解析千人毫秒级复用，支持百 MB 文档",
      },
      {
        dim: "跨端像素一致性",
        wasm: "默认轻量 SVG 实时预览（点 PNG / 导出 PDF 时走 tiny-skia 像素绘制）",
        legacy: "依赖客户端 PDF.js / 浏览器差异，偶发错位或模糊",
        ent: "服务端统一 tiny-skia 输出高清 PNG 与嵌字矢量 PDF，Windows / macOS / iOS / Android 逐像素一致",
      },
      {
        dim: "格式覆盖与在线编辑",
        wasm: "纯 Office 套件：DOCX / PPTX / XLSX / XLSM / CSV / WPS / 旧版 .doc/.xls/.ppt",
        legacy: "需自行拼装多套开源工具分别处理 PDF、OFD、CAD 与在线编辑，运维极重",
        ent: "全量 Office + PDF（PDFium）、OFD、CAD（DXF/DWG）、压缩包/音视频及 Univer 协同编辑",
      },
      {
        dim: "断网离线与信创适配",
        wasm: "纯前端静态包，天然零后端",
        legacy: "系统依赖庞杂，断网环境与国产 ARM64 信创服务器移植困难",
        ent: "标准全离线 Docker 镜像包，原生支持 Linux x86_64 与 ARM64（麒麟/统信/鲲鹏/飞腾）",
      },
      {
        dim: "防泄密与企业安全管控",
        wasm: "纯本地浏览器执行，文档不出访客设备",
        legacy: "通常缺少内置防泄密能力，需要业务方大量二次开发",
        ent: "断网内网隔离、动态明暗水印、只读防下载/防复制、阅后即焚与完整访问审计",
      },
    ],
    solutionsTitle: "重点交付的 4 大离线与企业能力",
    solutionsSub: "基于同一套纯 Rust 核心引擎，按需组合内网服务端、离线前端 SDK 与在线协同编辑。",
    solutions: [
      {
        icon: Server,
        title: "内网 / 离线私有化服务端版",
        desc: "Docker Compose 离线一键部署，开箱支持完整系统字体挂载、PDF（PDFium）/ OFD / CAD 扩展渲染、动态防泄密水印与 Valkey/RustFS 高并发缓存。",
        tags: ["全字体 1:1", "PDF / OFD / CAD", "水印防泄密", "高并发缓存"],
      },
      {
        icon: Layers,
        title: "纯前端离线 SDK 商用定制",
        desc: "面向需要零后端交付的商业产品：提供精简离线字体包打包方案、去品牌标识 / 定制预览 UI 交互、超大文档流式加载与内存专项调优。",
        tags: ["离线字体包", "去标识定制 UI", "大文件优化"],
      },
      {
        icon: FileSpreadsheet,
        title: "在线协同编辑（Univer）",
        desc: "深度集成 Univer 表格与文档在线编辑能力，支持预览与编辑无缝切换、角色权限隔离、版本留痕与编辑结果自动保存回传业务系统。",
        tags: ["Univer 编辑", "保存回传接口", "权限与版本"],
      },
      {
        icon: Headphones,
        title: "私有化部署技术支持与 SLA 保障",
        desc: "专属架构师一对一对接、断网/信创环境适配指导、行业复杂模板专项还原度调优及企业级 SLA 响应保障。",
        tags: ["架构师对接", "复杂模板调优", "SLA 保障"],
      },
    ],
    industriesTitle: "典型行业与落地场景",
    industriesSub: "广泛适用于替代 LibreOffice、外部云预览服务与存在 AGPL 风险的传统文档组件。",
    industries: [
      {
        icon: Landmark,
        title: "政企 / 军工断网内网",
        desc: "100% 物理断网交付，原生支持公文 OFD + PDF + Office 预览、明暗水印防拍屏，轻松通过零 AGPL 审计。",
      },
      {
        icon: Briefcase,
        title: "OA / ERP / 招投标平台",
        desc: "彻底告别 LibreOffice 内存爆炸与排队卡死，高并发承接标书、审批附件与财务报表秒开预览。",
      },
      {
        icon: ShieldAlert,
        title: "金融 / 法务防泄密场景",
        desc: "支持只读防下载/防复制、动态用户水印、阅后即焚与全链路日志审计，保障敏感合同数据不出内网。",
      },
      {
        icon: BookOpenCheck,
        title: "教培 / 出版复杂课件",
        desc: "精准还原密集数学公式、中日韩混排与多页精美 PPTX 讲义，PC / 平板 / 手机全端像素级一致。",
      },
    ],
    deliveryTitle: "开箱交付清单与 3 步零风险落地",
    deliverySub: "先用真实业务文档实测还原度，再在内网环境免费 POC 压测，满意后再正式采购。",
    deliverablesHeading: "交付物清单（开箱即用）",
    deliverables: [
      "全离线 Docker Compose 镜像包（零外网依赖，内置 RustFS / Valkey / PostgreSQL 编排）",
      "标准 OpenAPI REST 接口 + 可嵌入任意系统的 React / Vue / 原生 JS 预览组件 SDK",
      "原生支持 Linux x86_64 与 ARM64 架构（适配麒麟、统信 UOS、鲲鹏、飞腾等国产信创环境）",
      "企业/宿主机原厂字体一键挂载方案与批量复杂文档还原度自检脚本",
    ],
    stepsHeading: "3 步快速验证落地",
    steps: [
      {
        num: "01",
        title: "免费代测 3 份复杂文档（24 小时内）",
        desc: "把你最头疼的 3 份真实业务文件发给我们，免费跑出服务端 1:1 渲染高清对比图，眼见为实。",
      },
      {
        num: "02",
        title: "领取 7 天离线 POC 试用包",
        desc: "获取完整离线 Docker 评估镜像，直接部署到你们自己的内网测试机进行并发压测与接口联调。",
      },
      {
        num: "03",
        title: "正式授权交付与长期 SLA 护航",
        desc: "按需签发私有化服务端或纯前端离线 SDK 商用授权，提供专属研发对接、疑难模板调优与 SLA 保障。",
      },
    ],
    contactBadge: "免填表单 · 直连核心研发团队",
    contactTitle: "免费领取离线评估包 · 免费代测你的 3 份复杂文档",
    contactDesc:
      "不需要填写繁琐销售表单，直接发邮件或微信扫码对接核心研发。发来你最难的真实模板，先看 1:1 服务端还原效果再做选型决策。",
    contactPerks: [
      "免费代测最多 3 份复杂内部文档（DOCX / PPTX / XLSX / PDF / OFD），返回 1:1 渲染对比图",
      "免费领取本地离线 Docker Compose 试用评估包与部署架构白皮书",
      "获取内网私有化服务端或纯前端离线 SDK 定制方案与报价",
    ],
    emailLabel: "核心研发与商务邮箱",
    sendEmail: "发送邮件",
    copyEmail: "复制邮箱",
    copied: "已复制",
    githubLabel: "开源社区",
    githubAction: "访问 GitHub 仓库",
    qrTitle: "微信扫码直连研发",
    qrCaption: "微信扫一扫备注「oxpage 试用 / 离线」，优先发送离线评估包并安排代测",
    qrAlt: "oxpage 企业离线与私有化方案咨询微信二维码",
    mailSubject: "oxpage 离线评估包领取与 3 份文档免费代测咨询",
  },
} as const;

export function EnterpriseView({ lang, onOpenPlayground }: EnterpriseViewProps) {
  const t = COPY[lang];
  const [copied, setCopied] = useState(false);

  const handleCopyEmail = async () => {
    try {
      await navigator.clipboard.writeText(CONTACT_EMAIL);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch {
      // ignore clipboard errors
    }
  };

  const scrollToContact = () => {
    document.getElementById("enterprise-contact")?.scrollIntoView({ behavior: "smooth", block: "start" });
  };

  return (
    <section className="pb-14">
      <div className="mx-auto max-w-[1280px] px-6">
        {/* Hero */}
        <div className="pt-8 pb-7">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <Badge className="gap-1.5 px-3 py-1 text-xs">
              <Building2 className="size-3.5" />
              <span>{t.badge}</span>
            </Badge>
            <Button variant="ghost" size="sm" onClick={onOpenPlayground}>
              <ArrowLeft className="size-3.5" />
              <span>{t.backToPlayground}</span>
            </Button>
          </div>

          <div className="mt-4 flex flex-wrap items-end justify-between gap-6">
            <div className="max-w-[820px]">
              <h1 className="text-[28px] font-bold tracking-tight text-foreground sm:text-[34px] sm:leading-[1.2]">
                {t.title}
              </h1>
              <p className="mt-3 text-[14.5px] leading-relaxed text-slate-600">
                {t.subtitle}
              </p>
            </div>

            <div className="flex shrink-0 flex-wrap items-center gap-2.5">
              <Button variant="default" size="lg" onClick={scrollToContact} className="shadow-sm shadow-primary/25">
                <Gift className="size-4" />
                <span>{t.heroCta}</span>
                <ArrowDown className="size-4" />
              </Button>
            </div>
          </div>

          {/* 4 Hard-Metric KPI Strip */}
          <div className="mt-6 grid gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
            {t.kpis.map((kpi) => {
              const Icon = kpi.icon;
              return (
                <div
                  key={kpi.label}
                  className="rounded-xl border border-border bg-[#fafbfd] p-4 transition-colors hover:border-primary/30 hover:bg-white"
                >
                  <div className="flex items-center justify-between">
                    <span className="text-[22px] font-extrabold tracking-tight text-primary">{kpi.value}</span>
                    <div className="grid size-8 place-items-center rounded-lg bg-primary/10 text-primary">
                      <Icon className="size-4" />
                    </div>
                  </div>
                  <div className="mt-2 text-[13.5px] font-semibold text-foreground">{kpi.label}</div>
                  <p className="mt-1 mb-0 text-[12px] leading-relaxed text-slate-500">{kpi.desc}</p>
                </div>
              );
            })}
          </div>
        </div>

        {/* 3-Column Comparison Matrix */}
        <Card className="overflow-hidden border-border shadow-xs">
          <CardHeader className="border-b border-border bg-[#fafbfd] pb-4">
            <CardTitle className="text-[17.5px]">{t.compareTitle}</CardTitle>
            <CardDescription className="text-[13px]">{t.compareSub}</CardDescription>
          </CardHeader>
          <CardContent className="p-0">
            <div className="overflow-x-auto">
              <table className="w-full min-w-[860px] border-collapse text-left text-[13px]">
                <thead>
                  <tr className="border-b border-border bg-white text-xs">
                    <th className="w-[16%] px-4 py-3.5 font-semibold text-slate-500">{t.colDim}</th>
                    <th className="w-[26%] px-4 py-3.5 font-semibold text-slate-800">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span>{t.colWasm}</span>
                        <Badge variant="outline" className="text-[10.5px] font-medium">
                          {t.colWasmTag}
                        </Badge>
                      </div>
                    </th>
                    <th className="w-[27%] bg-slate-50/80 px-4 py-3.5 font-semibold text-slate-600">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span>{t.colLegacy}</span>
                        <Badge variant="outline" className="border-amber-300/80 bg-amber-50/70 text-[10.5px] font-medium text-amber-800">
                          {t.colLegacyTag}
                        </Badge>
                      </div>
                    </th>
                    <th className="w-[31%] bg-primary/[0.045] px-4 py-3.5 font-semibold text-primary">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span>{t.colEnt}</span>
                        <Badge variant="default" className="text-[10.5px] font-medium">
                          {t.colEntTag}
                        </Badge>
                      </div>
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-border">
                  {t.rows.map((row) => (
                    <tr key={row.dim} className="align-top transition-colors hover:bg-slate-50/40">
                      <td className="px-4 py-3.5 font-semibold text-slate-800">{row.dim}</td>
                      <td className="px-4 py-3.5 leading-relaxed text-slate-600">{row.wasm}</td>
                      <td className="bg-slate-50/50 px-4 py-3.5 leading-relaxed text-slate-500">
                        <div className="flex items-start gap-1.5">
                          <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-amber-500" />
                          <span>{row.legacy}</span>
                        </div>
                      </td>
                      <td className="bg-primary/[0.03] px-4 py-3.5 leading-relaxed font-medium text-slate-800">
                        <div className="flex items-start gap-2">
                          <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-primary" />
                          <span>{row.ent}</span>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </CardContent>
        </Card>

        {/* 4 Offline & Enterprise Demand Tracks */}
        <div className="mt-10">
          <h2 className="text-[20px] font-bold tracking-tight text-foreground">{t.solutionsTitle}</h2>
          <p className="mt-1 text-[13.5px] text-slate-500">{t.solutionsSub}</p>

          <div className="mt-4 grid gap-4 md:grid-cols-2">
            {t.solutions.map((item) => {
              const Icon = item.icon;
              return (
                <Card key={item.title} className="border-border bg-white shadow-xs transition-shadow hover:shadow-md">
                  <CardHeader className="pb-2.5">
                    <div className="flex items-center gap-2.5">
                      <div className="grid size-9 shrink-0 place-items-center rounded-xl bg-primary/10 text-primary">
                        <Icon className="size-4.5" />
                      </div>
                      <CardTitle className="text-[15.5px]">{item.title}</CardTitle>
                    </div>
                  </CardHeader>
                  <CardContent className="space-y-3 pt-0">
                    <p className="m-0 text-[13.5px] leading-relaxed text-slate-600">{item.desc}</p>
                    <div className="flex flex-wrap gap-1.5">
                      {item.tags.map((tag) => (
                        <Badge key={tag} variant="outline" className="bg-[#fafbfd] text-[11px] font-medium text-slate-600">
                          {tag}
                        </Badge>
                      ))}
                    </div>
                  </CardContent>
                </Card>
              );
            })}
          </div>
        </div>

        {/* Typical Industry Scenarios */}
        <div className="mt-10">
          <h2 className="text-[20px] font-bold tracking-tight text-foreground">{t.industriesTitle}</h2>
          <p className="mt-1 text-[13.5px] text-slate-500">{t.industriesSub}</p>

          <div className="mt-4 grid gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
            {t.industries.map((ind) => {
              const Icon = ind.icon;
              return (
                <div
                  key={ind.title}
                  className="rounded-xl border border-border bg-white p-4 shadow-2xs transition-colors hover:border-primary/30"
                >
                  <div className="flex items-center gap-2">
                    <div className="grid size-8 shrink-0 place-items-center rounded-lg bg-slate-100 text-slate-700">
                      <Icon className="size-4" />
                    </div>
                    <h3 className="text-[14px] font-semibold text-foreground">{ind.title}</h3>
                  </div>
                  <p className="mt-2.5 mb-0 text-[12.5px] leading-relaxed text-slate-600">{ind.desc}</p>
                </div>
              );
            })}
          </div>
        </div>

        {/* Turnkey Deliverables & 3-Step Rollout */}
        <div className="mt-10 rounded-2xl border border-border bg-[#fafbfd] p-6 sm:p-7">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="text-[20px] font-bold tracking-tight text-foreground">{t.deliveryTitle}</h2>
              <p className="mt-1 mb-0 text-[13.5px] text-slate-500">{t.deliverySub}</p>
            </div>
            <Badge variant="outline" className="gap-1.5 bg-white px-3 py-1 text-xs font-medium text-slate-700">
              <Cpu className="size-3.5 text-primary" />
              <span>Linux x86_64 · ARM64</span>
            </Badge>
          </div>

          <div className="mt-6 grid gap-6 lg:grid-cols-2">
            {/* Deliverables */}
            <div className="rounded-xl border border-border bg-white p-5">
              <div className="flex items-center gap-2 text-[14.5px] font-bold text-foreground">
                <PackageCheck className="size-4.5 text-primary" />
                <span>{t.deliverablesHeading}</span>
              </div>
              <ul className="mt-3.5 space-y-3 p-0 text-[13.5px] leading-relaxed text-slate-700">
                {t.deliverables.map((item) => (
                  <li key={item} className="flex items-start gap-2.5 list-none">
                    <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-emerald-600" />
                    <span>{item}</span>
                  </li>
                ))}
              </ul>
            </div>

            {/* 3-Step Rollout */}
            <div className="rounded-xl border border-border bg-white p-5">
              <div className="flex items-center gap-2 text-[14.5px] font-bold text-foreground">
                <Sparkles className="size-4.5 text-primary" />
                <span>{t.stepsHeading}</span>
              </div>
              <div className="mt-3.5 space-y-3.5">
                {t.steps.map((step) => (
                  <div key={step.num} className="flex items-start gap-3">
                    <span className="mt-0.5 inline-flex h-6 min-w-7 shrink-0 items-center justify-center rounded-md bg-primary/10 font-mono text-xs font-bold text-primary">
                      {step.num}
                    </span>
                    <div>
                      <div className="text-[13.5px] font-semibold text-foreground">{step.title}</div>
                      <p className="mt-0.5 mb-0 text-[12.5px] leading-relaxed text-slate-500">{step.desc}</p>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </div>
        </div>

        {/* High-Conversion Direct Contact Card (Lead Magnet + Email + Clean WeChat QR) */}
        <div
          id="enterprise-contact"
          className="mt-10 scroll-mt-20 rounded-2xl border border-primary/25 bg-gradient-to-br from-[#f3f7ff] via-white to-[#f8fafc] p-6 shadow-sm sm:p-8"
        >
          <div className="grid items-center gap-8 lg:grid-cols-[1fr_286px]">
            <div className="space-y-4">
              <Badge variant="default" className="gap-1.5 px-3 py-1 text-xs">
                <Gift className="size-3.5" />
                <span>{t.contactBadge}</span>
              </Badge>

              <div>
                <h2 className="text-[22px] font-bold tracking-tight text-foreground sm:text-[24px]">
                  {t.contactTitle}
                </h2>
                <p className="mt-2 max-w-[680px] text-[14px] leading-relaxed text-slate-600">{t.contactDesc}</p>
              </div>

              <ul className="space-y-2 p-0 text-[13.5px] text-slate-700">
                {t.contactPerks.map((perk) => (
                  <li key={perk} className="flex items-start gap-2 list-none font-medium">
                    <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-emerald-600" />
                    <span>{perk}</span>
                  </li>
                ))}
              </ul>

              <div className="flex flex-wrap items-center gap-3 pt-1">
                <div className="flex flex-wrap items-center gap-3 rounded-xl border border-border bg-white px-4 py-3 shadow-2xs">
                  <div className="grid size-9 place-items-center rounded-lg bg-primary/10 text-primary">
                    <Mail className="size-4.5" />
                  </div>
                  <div>
                    <div className="text-[11px] font-medium text-slate-500">{t.emailLabel}</div>
                    <a
                      href={`mailto:${CONTACT_EMAIL}?subject=${encodeURIComponent(t.mailSubject)}`}
                      className="font-mono text-[14.5px] font-semibold text-foreground hover:text-primary hover:underline"
                    >
                      {CONTACT_EMAIL}
                    </a>
                  </div>
                  <Separator orientation="vertical" className="mx-1 hidden h-7 sm:block" />
                  <div className="flex items-center gap-2">
                    <Button variant="default" size="sm" asChild>
                      <a href={`mailto:${CONTACT_EMAIL}?subject=${encodeURIComponent(t.mailSubject)}`}>
                        <Mail className="size-3.5" />
                        <span>{t.sendEmail}</span>
                      </a>
                    </Button>
                    <Button variant="outline" size="sm" onClick={() => void handleCopyEmail()}>
                      {copied ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                      <span>{copied ? t.copied : t.copyEmail}</span>
                    </Button>
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-2 text-xs text-slate-500">
                <span>{t.githubLabel}:</span>
                <a
                  href="https://github.com/oxpage/oxpage"
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex items-center gap-0.5 font-medium text-primary hover:underline"
                >
                  <span>{t.githubAction}</span>
                  <ArrowUpRight className="size-3.5" />
                </a>
              </div>
            </div>

            {/* Clean Cropped WeChat QR Card */}
            <div className="flex flex-col items-center rounded-2xl border border-emerald-200/80 bg-white p-5 text-center shadow-sm">
              <div className="inline-flex items-center gap-1.5 text-xs font-semibold text-emerald-700">
                <MessageCircle className="size-3.5" />
                <span>{t.qrTitle}</span>
              </div>
              <div className="mt-3 overflow-hidden rounded-xl border border-slate-200/80 bg-white p-1.5 shadow-2xs">
                <img
                  src={assetUrl("oxpage-assets/wechat-qr.png")}
                  alt={t.qrAlt}
                  width={184}
                  height={184}
                  loading="lazy"
                  className="block size-[184px] rounded-lg object-contain"
                />
              </div>
              <p className="mt-3 mb-0 text-[12px] leading-relaxed text-slate-500">{t.qrCaption}</p>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
