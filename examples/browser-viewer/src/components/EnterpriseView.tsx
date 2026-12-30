import { useState } from "react";
import {
  ArrowLeft,
  ArrowUpRight,
  Building2,
  Check,
  CheckCircle2,
  Copy,
  FileSpreadsheet,
  Headphones,
  Layers,
  Mail,
  MessageCircle,
  Server,
  ShieldCheck,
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
    badge: "Enterprise · Offline & Air-Gapped Solutions",
    title: "Client-Side WASM vs. Private Server Deployment",
    subtitle:
      "Both editions run the exact same pure-Rust, zero-AGPL layout kernel. Choose open-source browser WebAssembly for zero-backend privacy, or upgrade to our self-hosted / offline enterprise stack for 1:1 server fonts, PDF/OFD/CAD, collaborative editing, and high concurrency.",
    backToPlayground: "Back to Playground",
    compareTitle: "Edition Comparison Matrix",
    compareSub: "Same pure-Rust rendering kernel — different runtime environments and enterprise capabilities.",
    colDim: "Capability",
    colWasm: "Open-Source Browser WASM (oxpage)",
    colWasmTag: "MIT / Apache-2.0",
    colEnt: "Enterprise / Air-Gapped Edition",
    colEntTag: "Self-Hosted · Commercial",
    rows: [
      {
        dim: "Rendering Engine Core",
        wasm: "Pure-Rust zero-AGPL layout & rendering kernel",
        ent: "Identical pure-Rust zero-AGPL kernel + native multi-core scaling",
      },
      {
        dim: "Font Fidelity (Largest Difference)",
        wasm: "14 bundled open-source fonts; Chrome/Edge 1-click OS font sync reaches 1:1 (Safari/Firefox/mobile need manual upload)",
        ent: "Mounts full Windows / enterprise font library directly on server — 1:1 native typography out of the box on every browser & mobile device",
      },
      {
        dim: "Cross-Device Pixel Consistency",
        wasm: "Real-time vector SVG canvas by default (tiny-skia pixel-exact on PNG/PDF export)",
        ent: "Unified server-side tiny-skia HD PNG & embedded-font vector PDF — pixel-identical across Windows, macOS, iOS, and Android",
      },
      {
        dim: "Document Formats & Editing",
        wasm: "Office suite: DOCX, PPTX, XLSX, XLSM, CSV, TSV, WPS & legacy .doc/.xls/.ppt",
        ent: "Full Office + PDF (PDFium), OFD, CAD (DXF/DWG), archives/media & Univer collaborative editing",
      },
      {
        dim: "Large Files & Concurrency",
        wasm: "Single-thread browser WASM memory ceiling (best for files ≤ 50 MB)",
        ent: "Multi-core Rayon rendering + Valkey/RustFS cache (parse once, serve thousands instantly, 100+ MB files)",
      },
      {
        dim: "Security & Enterprise Governance",
        wasm: "100% client-side execution — documents never leave the user's browser",
        ent: "Air-gapped intranet deployment, dynamic watermarks, anti-download/copy, burn-after-read & audit logs",
      },
    ],
    solutionsTitle: "Offline & Enterprise Capabilities We Deliver",
    solutionsSub: "Tailored packages for intranet deployments, SaaS platforms, and ISV integrations.",
    solutions: [
      {
        icon: Server,
        title: "Air-Gapped Private Server Deployment",
        desc: "Docker Compose / single-cluster deployment with 1:1 full system fonts, PDF (PDFium), OFD, CAD preview, dynamic watermarks, anti-leak controls, and high-concurrency caching.",
        tags: ["1:1 Fonts", "PDF / OFD / CAD", "Watermarks", "High Concurrency"],
      },
      {
        icon: Layers,
        title: "Commercial Offline WASM SDK Customization",
        desc: "Zero-backend browser SDK tailored for commercial products: curated offline font packs, white-label UI customization, chunked loading, and large-file memory optimization.",
        tags: ["Offline Font Pack", "White-Label UI", "Large-File Tuning"],
      },
      {
        icon: FileSpreadsheet,
        title: "Collaborative Online Editing (Univer)",
        desc: "Seamless Univer spreadsheet & document editing integration with save-back webhooks, version snapshots, permission-scoped editing, and unified preview-to-edit UX.",
        tags: ["Univer Editing", "Save-Back API", "Version History"],
      },
      {
        icon: Headphones,
        title: "Private Deployment Support & Enterprise SLA",
        desc: "Dedicated engineering support for air-gapped networks, complex real-world template fidelity tuning, custom format extensions, and guaranteed SLA response.",
        tags: ["Dedicated Support", "Template Tuning", "SLA Guarantee"],
      },
    ],
    contactBadge: "Direct Engineering Contact",
    contactTitle: "Need Offline or Private Server Deployment?",
    contactDesc:
      "Reach out directly via email or WeChat — no forms required. Share your target formats (DOCX/PPTX/XLSX/PDF/OFD), deployment environment (intranet / air-gapped / cloud), and rough document scale so we can recommend the right architecture.",
    emailLabel: "Business & Technical Email",
    sendEmail: "Send Email",
    copyEmail: "Copy Email",
    copied: "Copied",
    githubLabel: "Open-Source Community",
    githubAction: "GitHub Repository",
    qrTitle: "WeChat Technical Consultation",
    qrCaption: "Scan with WeChat to connect directly with the engineering team",
    qrAlt: "WeChat QR code for oxpage enterprise and offline deployment consultation",
    mailSubject: "oxpage Offline / Private Deployment Inquiry",
  },
  zh: {
    badge: "企业级方案 · 离线与内网私有化部署",
    title: "开源纯前端版 vs. 企业离线私有化方案",
    subtitle:
      "两个版本共享同一套纯 Rust、零 AGPL 排版与渲染内核。如果你需要零后端成本与纯本地隐私，免费开源 WASM 版即可满足；如果需要全终端开箱 1:1 字体还原、PDF/OFD/CAD、在线协同编辑、防泄密水印与高并发缓存，欢迎了解企业离线与私有化方案。",
    backToPlayground: "返回在线演示",
    compareTitle: "核心能力与还原度对比矩阵",
    compareSub: "同一套纯 Rust 渲染内核，差异主要来自浏览器沙箱限制与企业级扩展能力。",
    colDim: "对比维度",
    colWasm: "开源纯前端 WASM 版（oxpage）",
    colWasmTag: "MIT / Apache-2.0",
    colEnt: "企业级离线 / 私有化版",
    colEntTag: "内网可部署 · 商业支持",
    rows: [
      {
        dim: "底层排版渲染内核",
        wasm: "纯 Rust 零 AGPL 引擎，在浏览器 WebAssembly 内执行",
        ent: "完全相同的纯 Rust 零 AGPL 内核 + 服务端原生多核加速",
      },
      {
        dim: "字体还原度（最大差异）",
        wasm: "内置 14 个开源替代字体；Chrome/Edge 点击一次「同步系统字体」可达 1:1（Safari/Firefox/手机端需手动导入）",
        ent: "服务端直接挂载完整 Windows / 企业字体库，任意浏览器与手机打开默认即 1:1 原厂字形，零弹窗零配置",
      },
      {
        dim: "跨端像素一致性",
        wasm: "默认轻量 SVG 实时渲染（点击 PNG / 导出 PDF 时走 tiny-skia 像素级绘制）",
        ent: "服务端统一由 tiny-skia 输出高清 PNG 与嵌字矢量 PDF，Windows / macOS / iOS / Android 逐像素完全一致",
      },
      {
        dim: "格式覆盖与在线编辑",
        wasm: "纯 Office 套件：DOCX / PPTX / XLSX / XLSM / CSV / TSV / WPS / 旧版 .doc/.xls/.ppt",
        ent: "全量 Office + PDF（PDFium）、OFD、CAD（DXF/DWG）、压缩包/音视频及 Univer 在线协同编辑",
      },
      {
        dim: "大文件与高并发缓存",
        wasm: "受限于浏览器单线程与 WASM 内存上限（建议单文件 ≤ 50 MB）",
        ent: "服务端多核并行 + Valkey / RustFS 渲染缓存（一次解析千人秒开，轻松承接百 MB 超大文档）",
      },
      {
        dim: "安全合规与防泄密管控",
        wasm: "纯本地浏览器运行，文档不出访客设备",
        ent: "支持完全断网/内网信创私有化部署、动态明暗水印、防下载/防复制、阅后即焚与访问审计",
      },
    ],
    solutionsTitle: "重点支持的 4 类离线与企业需求",
    solutionsSub: "覆盖政企内网断网部署、SaaS 集成、纯前端离线 SDK 商用定制与长期技术护航。",
    solutions: [
      {
        icon: Server,
        title: "内网 / 离线私有化服务端版",
        desc: "Docker Compose 离线一键部署，内置完整系统字体挂载、PDF（PDFium）/ OFD / CAD 扩展渲染、动态防泄密水印与 Valkey/RustFS 高并发缓存。",
        tags: ["全字体 1:1", "PDF / OFD / CAD", "水印防泄密", "高并发缓存"],
      },
      {
        icon: Layers,
        title: "纯前端离线 SDK 商用定制",
        desc: "面向需要零后端交付的商业产品：提供精简离线字体包打包方案、去品牌标识 / 定制预览 UI 交互、超大文档流式加载与内存专项调优。",
        tags: ["离线字体包", "品牌 UI 定制", "大文件优化"],
      },
      {
        icon: FileSpreadsheet,
        title: "在线协同编辑（Univer）",
        desc: "深度集成 Univer 表格与文档在线编辑能力，支持预览与编辑无缝切换、权限隔离、版本历史与编辑结果自动保存回传业务系统。",
        tags: ["Univer 编辑", "保存回传", "权限与版本"],
      },
      {
        icon: Headphones,
        title: "私有化部署技术支持与 SLA 保障",
        desc: "提供专属架构师对接、断网/信创环境适配指导、行业复杂模板专项还原度调优及企业级 SLA 响应保障。",
        tags: ["架构师对接", "复杂模板调优", "SLA 保障"],
      },
    ],
    contactBadge: "直接联系研发团队",
    contactTitle: "有离线或私有化部署需求？直接联系我们",
    contactDesc:
      "免填繁琐表单，直接发邮件或微信扫码沟通。沟通时可以简单说明你的文档格式（如 DOCX/PPTX/XLSX/PDF/OFD）、部署环境（内网离线 / 私有云 / 纯前端）和预估并发量，方便快速给出匹配方案与试用部署包。",
    emailLabel: "技术与商务联系邮箱",
    sendEmail: "发送邮件",
    copyEmail: "复制邮箱",
    copied: "已复制",
    githubLabel: "开源社区",
    githubAction: "访问 GitHub 仓库",
    qrTitle: "微信扫码咨询",
    qrCaption: "微信扫一扫直接联系研发，备注「oxpage 离线/私有化」优先通过",
    qrAlt: "oxpage 企业离线与私有化方案咨询微信二维码",
    mailSubject: "oxpage 离线/私有化部署需求咨询",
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

  return (
    <section className="pb-12">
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

          <h1 className="mt-3.5 text-[28px] font-bold tracking-tight text-foreground sm:text-[32px]">
            {t.title}
          </h1>
          <p className="mt-2.5 max-w-[880px] text-[14.5px] leading-relaxed text-slate-600">
            {t.subtitle}
          </p>
        </div>

        {/* Comparison Matrix */}
        <Card className="overflow-hidden border-border shadow-xs">
          <CardHeader className="border-b border-border bg-[#fafbfd] pb-4">
            <CardTitle className="text-[17px]">{t.compareTitle}</CardTitle>
            <CardDescription className="text-[13px]">{t.compareSub}</CardDescription>
          </CardHeader>
          <CardContent className="p-0">
            <div className="overflow-x-auto">
              <table className="w-full min-w-[720px] border-collapse text-left text-[13.5px]">
                <thead>
                  <tr className="border-b border-border bg-white text-xs">
                    <th className="w-[22%] px-5 py-3.5 font-semibold text-slate-500">{t.colDim}</th>
                    <th className="w-[37%] px-5 py-3.5 font-semibold text-slate-800">
                      <div className="flex flex-wrap items-center gap-2">
                        <span>{t.colWasm}</span>
                        <Badge variant="outline" className="text-[10.5px] font-medium">
                          {t.colWasmTag}
                        </Badge>
                      </div>
                    </th>
                    <th className="w-[41%] bg-primary/[0.035] px-5 py-3.5 font-semibold text-primary">
                      <div className="flex flex-wrap items-center gap-2">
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
                    <tr key={row.dim} className="align-top transition-colors hover:bg-slate-50/60">
                      <td className="px-5 py-3.5 font-semibold text-slate-800">{row.dim}</td>
                      <td className="px-5 py-3.5 leading-relaxed text-slate-600">{row.wasm}</td>
                      <td className="bg-primary/[0.025] px-5 py-3.5 leading-relaxed font-medium text-slate-800">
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

        {/* Direct Contact Card (Email + Clean WeChat QR, zero forms) */}
        <div className="mt-10 rounded-2xl border border-primary/20 bg-gradient-to-br from-[#f6f9ff] via-white to-[#f8fafc] p-6 shadow-sm sm:p-8">
          <div className="grid items-center gap-8 lg:grid-cols-[1fr_280px]">
            <div className="space-y-4">
              <Badge variant="default" className="gap-1.5 px-3 py-1 text-xs">
                <ShieldCheck className="size-3.5" />
                <span>{t.contactBadge}</span>
              </Badge>

              <div>
                <h2 className="text-[22px] font-bold tracking-tight text-foreground">{t.contactTitle}</h2>
                <p className="mt-2 max-w-[680px] text-[14px] leading-relaxed text-slate-600">{t.contactDesc}</p>
              </div>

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
                    <Button size="sm" asChild>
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
            <div className="flex flex-col items-center rounded-2xl border border-border bg-white p-5 text-center shadow-sm">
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
