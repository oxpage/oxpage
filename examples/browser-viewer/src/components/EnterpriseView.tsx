import { useState } from "react";
import {
  AlertTriangle,
  ArrowDown,
  ArrowLeft,
  Building2,
  Check,
  CheckCircle2,
  Copy,
  Gift,
  Mail,
  MessageCircle,
  ShieldCheck,
  Sparkles,
  WifiOff,
  Zap,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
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
    badge: "Enterprise · Air-Gapped & Self-Hosted",
    title: "Client-Side WASM vs. Private Offline Edition",
    subtitle:
      "Same pure-Rust, zero-AGPL rendering kernel — choose browser WASM for zero-backend static preview, or our offline server stack to replace LibreOffice with 1:1 fonts, WPS-friendly Office/PDF/OFD/CAD, PPTX animation playback, Univer editing, and watermarks.",
    heroCta: "Offline Evaluation & Contact",
    backToPlayground: "Back to Playground",
    kpis: [
      { icon: ShieldCheck, value: "Zero AGPL", label: "Audit-safe commercial license" },
      { icon: Zap, value: "≤ 200 MB", label: "80%+ lighter than LibreOffice" },
      { icon: WifiOff, value: "100% Offline", label: "Docker x86_64 & ARM64" },
      { icon: Sparkles, value: "1:1 Fonts", label: "Every browser & mobile" },
    ],
    colDim: "Dimension",
    colWasm: "Open-Source WASM",
    colWasmTag: "MIT / Apache-2.0",
    colLegacy: "LibreOffice / AGPL",
    colLegacyTag: "Traditional Stack",
    colEnt: "Enterprise Offline",
    colEntTag: "Self-Hosted",
    rows: [
      {
        dim: "License",
        wasm: "MIT OR Apache-2.0, zero AGPL",
        legacy: "AGPL copyleft risk (OnlyOffice/MuPDF) or high seat fees",
        ent: "100% zero-AGPL commercial license for intranet & ISV delivery",
      },
      {
        dim: "Font Fidelity",
        wasm: "14 open-source fonts (Chrome/Edge OS sync for 1:1)",
        legacy: "Frequent Linux font drift & broken line wrapping",
        ent: "Server-mounted Windows/corporate fonts — 1:1 out of the box on all devices",
      },
      {
        dim: "RAM & Scale",
        wasm: "Client browser memory limit (≤ 50 MB recommended)",
        legacy: "1–4 GB RAM per worker; hangs & OOM under concurrency",
        ent: "Native Rust ≤ 200 MB + Valkey/RustFS cache — parse once, serve thousands in ms",
      },
      {
        dim: "Formats & Features",
        wasm: "Static preview for Office & WPS-friendly: DOCX, PPTX, XLSX, CSV, .wps/.et/.dps",
        legacy: "Poor WPS/animation support; requires gluing separate tools for PDF, OFD, CAD & editing",
        ent: "Full Office & WPS-friendly + PDF (PDFium), OFD, CAD + PPTX animation playback & Univer editing",
      },
      {
        dim: "Offline & Security",
        wasm: "Pure client-side (zero server upload)",
        legacy: "No built-in watermarks / anti-download; brittle on ARM64",
        ent: "Air-gapped Docker (x86_64 & ARM64), dynamic watermarks, anti-download & audit",
      },
    ],
    contactBadge: "Engineering Contact · Offline Evaluation",
    contactTitle: "Offline Docker Evaluation & Real-Document Fidelity Benchmark",
    contactDesc:
      "Contact our engineering team directly with your target formats (DOCX/PPTX/XLSX/WPS/PDF/OFD) or sample templates. We provide 1:1 server-rendered comparison results and an air-gapped Docker Compose evaluation package with REST API / Viewer SDK.",
    offerTags: [
      "Air-Gapped Private Server",
      "Offline WASM SDK Customization",
      "PPTX Animation Playback",
      "Univer Collaborative Editing",
      "Linux x86_64 & ARM64 · SLA",
    ],
    emailLabel: "Engineering & Business Email",
    sendEmail: "Send Email",
    copyEmail: "Copy",
    copied: "Copied",
    qrTitle: "WeChat Technical Contact",
    qrCaption: "Scan & mention \"oxpage\" for technical discussion or evaluation",
    qrAlt: "WeChat QR code for oxpage enterprise offline consultation",
    mailSubject: "oxpage Offline Evaluation & Architecture Inquiry",
  },
  zh: {
    badge: "企业离线版 · 私有化部署",
    title: "开源纯前端 WASM vs. 企业离线私有化版",
    subtitle:
      "同一套零 AGPL 纯 Rust 内核：轻量零后端静态预览直接用开源 WASM；需要替代 LibreOffice、全端开箱 1:1 字体、WPS 友好、PPTX 动画放映、PDF/OFD/CAD、Univer 编辑与断网防泄密，直接用企业离线版。",
    heroCta: "离线评估与技术对接",
    backToPlayground: "返回演示",
    kpis: [
      { icon: ShieldCheck, value: "零 AGPL", label: "法务与信创审计无忧" },
      { icon: Zap, value: "≤ 200 MB", label: "比 LibreOffice 省 80%+ 内存" },
      { icon: WifiOff, value: "100% 断网", label: "离线 Docker · x86_64 / ARM64" },
      { icon: Sparkles, value: "全端 1:1", label: "服务端直挂原厂字体库" },
    ],
    colDim: "对比项",
    colWasm: "开源 WASM 版",
    colWasmTag: "MIT / Apache-2.0",
    colLegacy: "传统 LibreOffice / AGPL",
    colLegacyTag: "传统方案",
    colEnt: "企业离线版",
    colEntTag: "私有化部署",
    rows: [
      {
        dim: "协议合规",
        wasm: "MIT / Apache-2.0，零 AGPL",
        legacy: "AGPL 传染风险（OnlyOffice/MuPDF）或高昂年费",
        ent: "100% 零 AGPL 商业授权，政企交付与闭源集成无忧",
      },
      {
        dim: "字体还原",
        wasm: "14 开源字（Chrome/Edge 一键授权可 1:1）",
        legacy: "Linux 容器缺字严重，行高折行经常漂移",
        ent: "服务端直挂 Windows/企业字库，PC/手机开箱 1:1 像素一致",
      },
      {
        dim: "内存并发",
        wasm: "浏览器单线程内存受限（建议 ≤ 50 MB）",
        legacy: "单进程 1–4 GB 内存，高并发易卡死崩溃",
        ent: "Rust 原生 ≤ 200 MB + 缓存，一次解析千人毫秒级复用",
      },
      {
        dim: "格式与交互",
        wasm: "Office & WPS 友好（静态预览）：DOCX / PPTX / XLSX / CSV / .wps/.et/.dps",
        legacy: "对 WPS 特性与动画兼容差，且 PDF / OFD / CAD 与编辑需拼装多套工具",
        ent: "全量 Office + WPS 友好 + PDF / OFD / CAD + PPTX 动画放映与 Univer 在线编辑",
      },
      {
        dim: "离线安全",
        wasm: "纯前端零上传，适合轻量化场景",
        legacy: "缺少内置水印防下载，ARM64 信创移植困难",
        ent: "全离线 Docker（麒麟/统信/鲲鹏 ARM64）+ 动态水印防下载审计",
      },
    ],
    contactBadge: "研发直连 · 离线评估与技术对接",
    contactTitle: "提供离线评估镜像与复杂文档 1:1 实测",
    contactDesc:
      "如需评估内网断网部署或复杂文档（DOCX/PPTX/XLSX/WPS/PDF/OFD）还原效果，可直接邮件或微信联系研发团队，支持真实业务模板 1:1 服务端实测，并提供离线 Docker 评估包与 REST API / 前端 SDK 文档。",
    offerTags: [
      "内网离线私有化服务端",
      "纯前端离线 SDK 定制",
      "PPTX 动画放映",
      "Univer 在线协同编辑",
      "x86_64 / ARM64 信创 & SLA",
    ],
    emailLabel: "核心研发与商务邮箱",
    sendEmail: "发送邮件",
    copyEmail: "复制",
    copied: "已复制",
    qrTitle: "微信技术对接",
    qrCaption: "扫码备注「oxpage 离线评估」即可对接研发",
    qrAlt: "oxpage 企业离线版咨询微信二维码",
    mailSubject: "oxpage 离线评估与私有化架构咨询",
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
    document.getElementById("enterprise-contact")?.scrollIntoView({ behavior: "smooth", block: "center" });
  };

  return (
    <section className="pb-10">
      <div className="mx-auto max-w-[1160px] px-4 sm:px-6">
        {/* 1. Compact Hero + 4 Inline KPIs */}
        <div className="pt-5 pb-5 sm:pt-7">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Badge className="gap-1.5 px-2.5 py-0.5 text-xs">
              <Building2 className="size-3.5" />
              <span>{t.badge}</span>
            </Badge>
            <Button variant="ghost" size="sm" onClick={onOpenPlayground}>
              <ArrowLeft className="size-3.5" />
              <span>{t.backToPlayground}</span>
            </Button>
          </div>

          <div className="mt-3 flex flex-wrap items-end justify-between gap-4">
            <div className="max-w-[740px]">
              <h1 className="text-[22px] leading-snug font-bold tracking-tight text-foreground sm:text-[30px]">
                {t.title}
              </h1>
              <p className="mt-1.5 mb-0 text-[13.5px] leading-relaxed text-slate-600">
                {t.subtitle}
              </p>
            </div>

            <Button variant="default" size="lg" onClick={scrollToContact} className="shrink-0 shadow-sm shadow-primary/20">
              <Gift className="size-4" />
              <span>{t.heroCta}</span>
              <ArrowDown className="size-4" />
            </Button>
          </div>

          <div className="mt-5 grid gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
            {t.kpis.map((kpi) => {
              const Icon = kpi.icon;
              return (
                <div
                  key={kpi.value}
                  className="flex items-center gap-3 rounded-xl border border-border bg-[#fafbfd] px-3.5 py-2.5"
                >
                  <div className="grid size-8 shrink-0 place-items-center rounded-lg bg-primary/10 text-primary">
                    <Icon className="size-4" />
                  </div>
                  <div className="min-w-0">
                    <div className="text-[15px] font-extrabold leading-tight text-primary">{kpi.value}</div>
                    <div className="truncate text-[12px] text-slate-600">{kpi.label}</div>
                  </div>
                </div>
              );
            })}
          </div>
        </div>

        {/* 2. Crisp 5-Row 3-Way Comparison Table */}
        <Card className="overflow-hidden border-border shadow-xs">
          <CardContent className="p-0">
            <div className="overflow-x-auto">
              <table className="w-full min-w-[780px] border-collapse text-left text-[13px]">
                <thead>
                  <tr className="border-b border-border bg-[#fafbfd] text-xs">
                    <th className="w-[12%] px-4 py-3 font-semibold text-slate-500">{t.colDim}</th>
                    <th className="w-[26%] px-4 py-3 font-semibold text-slate-800">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span>{t.colWasm}</span>
                        <Badge variant="outline" className="text-[10px] font-medium">
                          {t.colWasmTag}
                        </Badge>
                      </div>
                    </th>
                    <th className="w-[28%] bg-slate-100/60 px-4 py-3 font-semibold text-slate-600">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span>{t.colLegacy}</span>
                        <Badge variant="outline" className="border-amber-300/80 bg-amber-50/70 text-[10px] font-medium text-amber-800">
                          {t.colLegacyTag}
                        </Badge>
                      </div>
                    </th>
                    <th className="w-[34%] bg-primary/[0.05] px-4 py-3 font-semibold text-primary">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span>{t.colEnt}</span>
                        <Badge variant="default" className="text-[10px] font-medium">
                          {t.colEntTag}
                        </Badge>
                      </div>
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-border">
                  {t.rows.map((row) => (
                    <tr key={row.dim} className="align-top transition-colors hover:bg-slate-50/50">
                      <td className="px-4 py-3 font-semibold text-slate-800">{row.dim}</td>
                      <td className="px-4 py-3 leading-snug text-slate-600">{row.wasm}</td>
                      <td className="bg-slate-50/50 px-4 py-3 leading-snug text-slate-500">
                        <div className="flex items-start gap-1.5">
                          <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-amber-500" />
                          <span>{row.legacy}</span>
                        </div>
                      </td>
                      <td className="bg-primary/[0.03] px-4 py-3 leading-snug font-medium text-slate-800">
                        <div className="flex items-start gap-1.5">
                          <CheckCircle2 className="mt-0.5 size-3.5 shrink-0 text-primary" />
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

        {/* 3. All-in-One Offerings + Lead Magnet + Direct Email & WeChat QR Card */}
        <div
          id="enterprise-contact"
          className="mt-6 scroll-mt-20 rounded-2xl border border-primary/25 bg-gradient-to-br from-[#f3f7ff] via-white to-[#f8fafc] p-5 shadow-sm sm:p-7"
        >
          <div className="grid items-center gap-6 lg:grid-cols-[1fr_240px]">
            <div className="space-y-3.5">
              <Badge variant="default" className="gap-1.5 px-2.5 py-0.5 text-xs">
                <Gift className="size-3.5" />
                <span>{t.contactBadge}</span>
              </Badge>

              <div>
                <h2 className="text-[20px] font-bold tracking-tight text-foreground sm:text-[22px]">
                  {t.contactTitle}
                </h2>
                <p className="mt-1.5 mb-0 max-w-[680px] text-[13.5px] leading-relaxed text-slate-600">
                  {t.contactDesc}
                </p>
              </div>

              <div className="flex flex-wrap gap-2">
                {t.offerTags.map((tag) => (
                  <span
                    key={tag}
                    className="inline-flex items-center gap-1.5 rounded-full border border-primary/20 bg-white px-3 py-1 text-xs font-medium text-slate-700"
                  >
                    <CheckCircle2 className="size-3.5 text-emerald-600" />
                    <span>{tag}</span>
                  </span>
                ))}
              </div>

              <div className="flex flex-wrap items-center gap-3 pt-1">
                <div className="flex flex-wrap items-center gap-3 rounded-xl border border-border bg-white px-3.5 py-2.5 shadow-2xs">
                  <div className="grid size-8 place-items-center rounded-lg bg-primary/10 text-primary">
                    <Mail className="size-4" />
                  </div>
                  <div>
                    <div className="text-[11px] font-medium text-slate-500">{t.emailLabel}</div>
                    <a
                      href={`mailto:${CONTACT_EMAIL}?subject=${encodeURIComponent(t.mailSubject)}`}
                      className="font-mono text-[14px] font-semibold text-foreground hover:text-primary hover:underline"
                    >
                      {CONTACT_EMAIL}
                    </a>
                  </div>
                  <Separator orientation="vertical" className="mx-0.5 hidden h-6 sm:block" />
                  <div className="flex items-center gap-1.5">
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
            </div>

            {/* Clean Cropped WeChat QR */}
            <div className="flex flex-col items-center rounded-2xl border border-emerald-200/80 bg-white p-4 text-center shadow-sm">
              <div className="inline-flex items-center gap-1.5 text-xs font-semibold text-emerald-700">
                <MessageCircle className="size-3.5" />
                <span>{t.qrTitle}</span>
              </div>
              <div className="mt-2.5 overflow-hidden rounded-xl border border-slate-200/80 bg-white p-1">
                <img
                  src={assetUrl("oxpage-assets/wechat-qr.png")}
                  alt={t.qrAlt}
                  width={164}
                  height={164}
                  loading="lazy"
                  className="block size-[164px] rounded-lg object-contain"
                />
              </div>
              <p className="mt-2.5 mb-0 text-[11.5px] leading-snug text-slate-500">{t.qrCaption}</p>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
