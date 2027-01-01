import { useState } from "react";
import {
  ArrowRight,
  Check,
  Copy,
  Mail,
  MessageCircle,
  Sparkles,
  X,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Separator } from "@/components/ui/separator";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { Lang } from "@/data/i18n";
import { assetUrl } from "@/lib/assets";

interface EnterpriseViewProps {
  lang: Lang;
  onOpenPlayground: () => void;
}

const CONTACT_EMAIL = "ooxpage@gmail.com";

type CellValue = boolean | { zh: string; en: string };

interface MatrixRow {
  labelZh: string;
  labelEn: string;
  open: CellValue;
  pro: CellValue;
}

const MATRIX_ROWS: readonly MatrixRow[] = [
  {
    labelZh: "浏览器本地 WASM（零上传）",
    labelEn: "In-browser WASM (zero upload)",
    open: true,
    pro: { zh: "私有化 / 离线", en: "On-Prem / Offline" },
  },
  {
    labelZh: "DOCX / PPTX / XLSX / CSV / 旧版 Office",
    labelEn: "DOCX / PPTX / XLSX / CSV & legacy Office",
    open: true,
    pro: true,
  },
  {
    labelZh: "WPS 友好（.wps / .et / .dps）",
    labelEn: "WPS-friendly (.wps / .et / .dps)",
    open: true,
    pro: true,
  },
  {
    labelZh: "SVG / PNG（透明划词层）/ 矢量 PDF 1.7（书签与内外链）",
    labelEn: "SVG / PNG (selectable text layer) / PDF 1.7 (outlines & links)",
    open: true,
    pro: true,
  },
  {
    labelZh: "全端 1:1 原厂字体（PC / 手机 / 微信免授权）",
    labelEn: "1:1 OS fonts across all browsers & mobile",
    open: false,
    pro: true,
  },
  {
    labelZh: "服务端零 LibreOffice 共享缓存与高并发（空载 ~4 MB）",
    labelEn: "Zero-LibreOffice shared cache & high concurrency (~4 MB idle)",
    open: false,
    pro: true,
  },
  {
    labelZh: "超大文档（50–500 MB）稳定渲染",
    labelEn: "Large documents (50–500 MB)",
    open: false,
    pro: true,
  },
  {
    labelZh: "PDF（PDFium）/ OFD / CAD 扩展预览",
    labelEn: "PDF (PDFium) / OFD / CAD preview",
    open: false,
    pro: true,
  },
  {
    labelZh: "PPTX 动画放映",
    labelEn: "PPTX animation playback",
    open: false,
    pro: true,
  },
  {
    labelZh: "Univer 在线协同编辑",
    labelEn: "Univer collaborative editing",
    open: false,
    pro: true,
  },
  {
    labelZh: "防下载、动态水印与操作审计",
    labelEn: "Anti-download, dynamic watermarks & audit",
    open: false,
    pro: true,
  },
  {
    labelZh: "全离线 Docker 交付包（11 容器仅 956 MB · x86_64/ARM64）",
    labelEn: "Air-gapped Docker bundle (11 containers, 956 MB · x86_64/ARM64)",
    open: false,
    pro: true,
  },
  {
    labelZh: "授权方式",
    labelEn: "License",
    open: { zh: "MIT / Apache-2.0", en: "MIT / Apache-2.0" },
    pro: { zh: "零 AGPL 商业授权", en: "Zero-AGPL Commercial" },
  },
];

function MatrixCell({
  value,
  lang,
  accent = false,
}: {
  value: CellValue;
  lang: Lang;
  accent?: boolean;
}) {
  if (typeof value === "boolean") {
    return value ? (
      <span
        className={
          accent
            ? "inline-flex size-6 items-center justify-center rounded-full bg-primary/12 text-primary"
            : "inline-flex size-6 items-center justify-center rounded-full bg-emerald-500/12 text-emerald-600"
        }
        aria-label="Supported"
      >
        <Check className="size-3.5 stroke-[2.5]" />
      </span>
    ) : (
      <span
        className="inline-flex size-6 items-center justify-center rounded-full bg-muted text-muted-foreground/55"
        aria-label="Not included"
      >
        <X className="size-3.5 stroke-[2.2]" />
      </span>
    );
  }
  return (
    <span className={accent ? "text-xs font-semibold text-primary" : "text-xs font-medium text-foreground"}>
      {value[lang]}
    </span>
  );
}

const COPY = {
  en: {
    badge: "Open-Core",
    title: "Open Source vs. Enterprise Offline",
    subtitle: "Same zero-AGPL pure-Rust kernel — choose browser WASM or air-gapped self-hosted.",
    ossTitle: "oxpage Open Source",
    ossBadge: "MIT / Apache-2.0",
    ossSub: "Zero-backend browser preview",
    ossStat: "0 Backend",
    ossStatSub: "2.3 MB WASM · Local",
    ossBullets: [
      "16 formats: DOCX, PPTX, XLSX, CSV, WPS, Legacy, RTF & ODF",
      "160+ Excel formulas, 3D/Bubble/Stock/Surface & ChartEx charts",
      "Vector SVG, PNG & PDF 1.7 (outlines, URI & #anchor links)",
    ],
    ossCta: "Open Playground",
    proTitle: "oxpage Enterprise Offline",
    proBadge: "Zero LibreOffice · Zero AGPL",
    proSub: "Private server & drop-in LibreOffice replacement",
    proStat: "956 MB",
    proStatSub: "Full 11-container offline bundle · ~4 MB idle engine",
    proBullets: [
      "Server-mounted 1:1 OS fonts on PC, mobile & WeChat",
      "PDF (PDFium) / OFD / CAD, PPTX animations & Univer editing",
      "PNG selectable text layer, dynamic watermarks & x86_64/ARM64",
    ],
    proCta: "Request Offline Evaluation",
    colFeature: "Feature",
    colOss: "Open Source",
    colPro: "Enterprise Offline",
    contactTitle: "Offline Evaluation & 1:1 Benchmark",
    contactDesc: "Send sample templates for a 1:1 server render benchmark or request the air-gapped Docker evaluation package.",
    emailLabel: "Engineering Email",
    sendEmail: "Email",
    copyEmail: "Copy",
    copied: "Copied",
    qrTitle: "WeChat Contact",
    qrCaption: "Mention \"oxpage\"",
    qrAlt: "WeChat QR code for oxpage",
    mailSubject: "oxpage Offline Evaluation",
  },
  zh: {
    badge: "Open-Core",
    title: "开源版 vs. 企业离线版",
    subtitle: "同一套零 AGPL 纯 Rust 内核，按需选择浏览器本地 WASM 或私有化离线部署。",
    ossTitle: "oxpage 开源版",
    ossBadge: "MIT / Apache-2.0",
    ossSub: "浏览器纯前端零后端预览",
    ossStat: "0 后端",
    ossStatSub: "2.3 MB WASM · 零上传",
    ossBullets: [
      "16 种格式：DOCX / PPTX / XLSX / CSV / WPS / 旧版 / RTF / ODF",
      "160+ Excel 公式、3D / 气泡 / 股价 / 曲面与 ChartEx 图表",
      "原生输出 SVG / PNG / 矢量 PDF 1.7（含书签与内外链跳转）",
    ],
    ossCta: "进入在线演示",
    proTitle: "oxpage 企业离线版",
    proBadge: "零 LibreOffice · 零 AGPL",
    proSub: "彻底替代 LibreOffice 与内网私有化交付",
    proStat: "956 MB",
    proStatSub: "全栈 11 容器离线包 · 引擎空载仅 ~4 MB",
    proBullets: [
      "全端 1:1 原厂字体（PC / 手机 / 微信免授权）",
      "PDF (PDFium) / OFD / CAD + PPTX 动画 + Univer 编辑",
      "透明划词复制层、防下载水印与 x86_64 / ARM64 信创镜像",
    ],
    proCta: "获取离线评估包",
    colFeature: "功能对比",
    colOss: "开源版",
    colPro: "企业离线版",
    contactTitle: "离线评估与复杂文档 1:1 实测",
    contactDesc: "支持真实模板服务端 1:1 还原实测，提供断网 Docker 评估镜像与 SDK 文档。",
    emailLabel: "研发对接邮箱",
    sendEmail: "发邮件",
    copyEmail: "复制",
    copied: "已复制",
    qrTitle: "微信技术对接",
    qrCaption: "扫码备注「oxpage」",
    qrAlt: "oxpage 企业离线版微信二维码",
    mailSubject: "oxpage 离线评估咨询",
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
    <section className="mx-auto max-w-[1040px] space-y-7 px-4 py-8 sm:px-6 sm:py-10">
      {/* Compact Centered Header */}
      <div className="space-y-2 text-center">
        <Badge variant="outline" className="font-mono text-[11px]">
          {t.badge}
        </Badge>
        <h1 className="text-2xl font-bold tracking-tight text-foreground sm:text-3xl">{t.title}</h1>
        <p className="mx-auto max-w-xl text-sm text-muted-foreground">{t.subtitle}</p>
      </div>

      {/* Two Crisp Edition Summary Cards */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <Card className="flex flex-col">
          <CardHeader className="pb-3">
            <div className="flex items-center justify-between gap-2">
              <CardTitle className="text-base">{t.ossTitle}</CardTitle>
              <Badge variant="outline" className="text-[11px]">
                {t.ossBadge}
              </Badge>
            </div>
            <CardDescription className="text-xs">{t.ossSub}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col justify-between gap-4">
            <div className="space-y-2.5">
              <div className="flex items-baseline gap-2">
                <span className="font-mono text-2xl font-bold">{t.ossStat}</span>
                <span className="text-xs text-muted-foreground">{t.ossStatSub}</span>
              </div>
              <ul className="space-y-1.5 text-xs text-muted-foreground">
                {t.ossBullets.map((item) => (
                  <li key={item} className="flex items-center gap-2">
                    <Check className="size-3.5 shrink-0 text-emerald-600" />
                    <span>{item}</span>
                  </li>
                ))}
              </ul>
            </div>
            <Button variant="outline" size="sm" onClick={onOpenPlayground} className="w-full">
              <span>{t.ossCta}</span>
              <ArrowRight className="size-3.5" />
            </Button>
          </CardContent>
        </Card>

        <Card className="flex flex-col border-primary/40 bg-gradient-to-b from-blue-50/45 via-card to-card">
          <CardHeader className="pb-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5">
                <Sparkles className="size-4 text-primary" />
                <CardTitle className="text-base">{t.proTitle}</CardTitle>
              </div>
              <Badge variant="default" className="text-[11px]">
                {t.proBadge}
              </Badge>
            </div>
            <CardDescription className="text-xs">{t.proSub}</CardDescription>
          </CardHeader>
          <CardContent className="flex flex-1 flex-col justify-between gap-4">
            <div className="space-y-2.5">
              <div className="flex items-baseline gap-2">
                <span className="font-mono text-2xl font-bold text-primary">{t.proStat}</span>
                <span className="text-xs text-muted-foreground">{t.proStatSub}</span>
              </div>
              <ul className="space-y-1.5 text-xs text-muted-foreground">
                {t.proBullets.map((item) => (
                  <li key={item} className="flex items-center gap-2">
                    <Check className="size-3.5 shrink-0 text-primary" />
                    <span>{item}</span>
                  </li>
                ))}
              </ul>
            </div>
            <Button variant="default" size="sm" onClick={scrollToContact} className="w-full">
              <span>{t.proCta}</span>
              <ArrowRight className="size-3.5" />
            </Button>
          </CardContent>
        </Card>
      </div>

      {/* Clean ✓ / ✕ Feature Comparison Matrix */}
      <Card className="overflow-hidden">
        <Table>
          <TableHeader className="bg-muted/50">
            <TableRow className="hover:bg-transparent">
              <TableHead className="w-[52%] text-foreground">{t.colFeature}</TableHead>
              <TableHead className="w-[24%] whitespace-nowrap text-center text-foreground">{t.colOss}</TableHead>
              <TableHead className="w-[24%] whitespace-nowrap bg-blue-50/50 text-center text-primary">{t.colPro}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {MATRIX_ROWS.map((row) => (
              <TableRow key={row.labelEn}>
                <TableCell className="py-3 text-xs font-medium text-foreground sm:text-sm">
                  {lang === "zh" ? row.labelZh : row.labelEn}
                </TableCell>
                <TableCell className="py-3 text-center">
                  <MatrixCell value={row.open} lang={lang} />
                </TableCell>
                <TableCell className="bg-blue-50/25 py-3 text-center">
                  <MatrixCell value={row.pro} lang={lang} accent />
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </Card>

      {/* Compact Contact & QR Card */}
      <div
        id="enterprise-contact"
        className="scroll-mt-20 rounded-2xl border border-primary/25 bg-gradient-to-br from-[#f3f7ff] via-white to-[#f8fafc] p-5 sm:p-6"
      >
        <div className="grid items-center gap-6 md:grid-cols-[1fr_200px]">
          <div className="space-y-3.5">
            <div>
              <h2 className="text-lg font-bold tracking-tight text-foreground sm:text-xl">{t.contactTitle}</h2>
              <p className="mt-1 mb-0 text-[13.5px] leading-relaxed text-muted-foreground">{t.contactDesc}</p>
            </div>

            <div className="inline-flex flex-wrap items-center gap-3 rounded-xl border border-border bg-white px-3.5 py-2.5 shadow-2xs">
              <div className="grid size-8 place-items-center rounded-lg bg-primary/10 text-primary">
                <Mail className="size-4" />
              </div>
              <div>
                <div className="text-[11px] font-medium text-muted-foreground">{t.emailLabel}</div>
                <a
                  href={`mailto:${CONTACT_EMAIL}?subject=${encodeURIComponent(t.mailSubject)}`}
                  className="font-mono text-sm font-semibold text-foreground hover:text-primary hover:underline"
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

          <div className="flex flex-col items-center rounded-xl border border-emerald-200/80 bg-white p-3.5 text-center shadow-2xs">
            <div className="inline-flex items-center gap-1.5 text-xs font-semibold text-emerald-700">
              <MessageCircle className="size-3.5" />
              <span>{t.qrTitle}</span>
            </div>
            <div className="mt-2 overflow-hidden rounded-lg border border-slate-200/80 bg-white p-1">
              <img
                src={assetUrl("oxpage-assets/wechat-qr.png")}
                alt={t.qrAlt}
                width={144}
                height={144}
                loading="lazy"
                className="block size-[144px] rounded object-contain"
              />
            </div>
            <p className="mt-2 mb-0 text-[11px] text-muted-foreground">{t.qrCaption}</p>
          </div>
        </div>
      </div>
    </section>
  );
}
