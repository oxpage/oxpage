import { useEffect, useRef, useState, type ChangeEvent } from "react";
import {
  ArrowUpRight,
  Box,
  Check,
  ChevronLeft,
  ChevronRight,
  Code2,
  Download,
  FileDown,
  FolderOpen,
  ImageDown,
  Info,
  Loader2,
  Lock,
  Maximize2,
  Minimize2,
  Minus,
  MonitorDown,
  Play,
  Plus,
  Sparkles,
  Type,
  X,
} from "lucide-react";
import { CodeCard } from "@/components/CodeCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Separator } from "@/components/ui/separator";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import {
  SHOWCASE_CATALOG,
  getSnippetForFile,
  type SampleKind,
} from "@/data/catalog";
import { UI_COPY, type Lang } from "@/data/i18n";
import { assetUrl } from "@/lib/assets";
import { cn } from "@/lib/utils";

const DOT_COLORS: Record<SampleKind, string> = {
  pptx: "bg-amber-500",
  xlsx: "bg-emerald-500",
  docx: "bg-primary",
  csv: "bg-indigo-500",
};

export interface PlaygroundViewProps {
  lang: Lang;
  activeTab: "preview" | "code";
  onChangeTab: (tab: "preview" | "code") => void;
  activeSampleId: string;
  activeFilename: string;
  docKind: string;
  pageCount: number;
  currentPage: number;
  onSelectPage: (idx: number) => void;
  sheetNames: readonly string[];
  currentSheet: number;
  onSelectSheet: (idx: number) => void;
  sheetMode: "print" | "viewport";
  onChangeSheetMode: (mode: "print" | "viewport") => void;
  zoom: number;
  onZoomChange: (nextZoom: number) => void;
  svgHtml: string;
  thumbnails: Record<number, string>;
  onRequestThumbnail: (pageIndex: number) => void;
  loadingMessage: string | null;
  errorMessage: string | null;
  unsupportedNotice: { filename: string; ext: "pdf" | "ofd" } | null;
  onDismissUnsupportedNotice: () => void;
  timing: { openMs: string | null; renderMs: string } | null;
  fontFaceCount: number;
  canSyncSystemFonts: boolean;
  systemFontState: "idle" | "syncing" | "synced" | "denied" | "empty";
  fontActionFeedback: boolean;
  syncedFontSummary: { count: number; families: string[] } | null;
  fontBannerDismissed: boolean;
  onDismissFontBanner: () => void;
  showCoachmark: boolean;
  onDismissCoachmark: () => void;
  onRegisterFontPicker: (trigger: () => void) => void;
  onSyncSystemFonts: () => void;
  isFullscreen: boolean;
  onToggleFullscreen: (el: HTMLElement | null) => void;
  onSelectFormat: (kind: SampleKind) => void;
  onOpen3dShowcase: () => void;
  passwordPrompt: { filename: string; invalidAttempt: boolean } | null;
  onSubmitPassword: (password: string) => void;
  onCancelPassword: () => void;
  onOpenLocalFile: (file: File) => void;
  onLoadFonts: (files: FileList) => void;
  onExportPng: () => void;
  onExportPdf: () => void;
  onGoShowcase: () => void;
  onGoFormatsDoc: () => void;
  onGoFrameworksDoc: () => void;
  onGoEnterprise: () => void;
}

export function PlaygroundView({
  lang,
  activeTab,
  onChangeTab,
  activeSampleId,
  activeFilename,
  docKind,
  pageCount,
  currentPage,
  onSelectPage,
  sheetNames,
  currentSheet,
  onSelectSheet,
  sheetMode,
  onChangeSheetMode,
  zoom,
  onZoomChange,
  svgHtml,
  thumbnails,
  onRequestThumbnail,
  loadingMessage,
  errorMessage,
  unsupportedNotice,
  onDismissUnsupportedNotice,
  timing,
  fontFaceCount,
  canSyncSystemFonts,
  systemFontState,
  fontActionFeedback,
  syncedFontSummary,
  fontBannerDismissed,
  onDismissFontBanner,
  showCoachmark,
  onDismissCoachmark,
  onRegisterFontPicker,
  onSyncSystemFonts,
  isFullscreen,
  onToggleFullscreen,
  onSelectFormat,
  onOpen3dShowcase,
  passwordPrompt,
  onSubmitPassword,
  onCancelPassword,
  onOpenLocalFile,
  onLoadFonts,
  onExportPng,
  onExportPdf,
  onGoShowcase,
  onGoFormatsDoc,
  onGoFrameworksDoc,
  onGoEnterprise,
}: PlaygroundViewProps) {
  const c = UI_COPY[lang];
  const frameRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const fontInputRef = useRef<HTMLInputElement>(null);
  const [pwdInput, setPwdInput] = useState("");

  useEffect(() => {
    if (!passwordPrompt) setPwdInput("");
  }, [passwordPrompt]);

  useEffect(() => {
    onRegisterFontPicker(() => fontInputRef.current?.click());
  }, [onRegisterFontPicker]);

  const activeEntry = SHOWCASE_CATALOG.find((item) => item.id === activeSampleId);

  const hasDoc = pageCount > 0 && !loadingMessage && !errorMessage && !unsupportedNotice;
  const isViewport = docKind === "xlsx" && sheetMode === "viewport";
  const showThumbRail = hasDoc && pageCount > 1 && !isViewport;
  const currentKind = activeEntry?.kind ?? "";

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (file) onOpenLocalFile(file);
    e.target.value = "";
  };

  const handleFontChange = (e: ChangeEvent<HTMLInputElement>) => {
    if (e.target.files?.length) onLoadFonts(e.target.files);
    e.target.value = "";
  };

  return (
    <section className="pb-6">
      <div className="mx-auto max-w-[1280px] px-3.5 sm:px-6">
        {/* Univer-style Breadcrumb & Action Header */}
        <div className="pt-4 pb-3.5 sm:pt-5 sm:pb-4">
          <div className="flex flex-wrap items-center gap-1.5 text-xs text-slate-400">
            <button
              type="button"
              onClick={onGoShowcase}
              className="shrink-0 cursor-pointer text-slate-500 transition-colors hover:text-foreground"
            >
              {c.showcase}
            </button>
            <span>›</span>
            <span className="shrink-0 uppercase">{docKind || "PPTX"}</span>
            <span>›</span>
            <span className="min-w-0 truncate font-medium text-foreground">
              {activeFilename || "oxpage-launch-deck-zh.pptx"}
            </span>
          </div>

          <div className="mt-2 flex flex-wrap items-end justify-between gap-3 sm:mt-2.5 sm:gap-4">
            <div className="min-w-0 flex-1 basis-full sm:basis-[420px]">
              <h1 className="m-0 text-[20px] leading-snug font-bold tracking-tight text-foreground sm:text-[26px]">
                {activeEntry ? activeEntry[lang].title : activeFilename || c.playground}
              </h1>
              <p className="mt-1 text-[13px] leading-relaxed text-slate-500 sm:mt-1.5 sm:text-[13.5px]">
                {activeEntry ? activeEntry[lang].desc : c.localDesc}
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {activeEntry && (
                <Button variant="outline" asChild>
                  <a href={assetUrl(`samples/${activeEntry.file}`)} download={activeEntry.file}>
                    <Download />
                    <span>{c.downloadSample}</span>
                  </a>
                </Button>
              )}

              <Button variant="outline" onClick={() => fileInputRef.current?.click()}>
                <FolderOpen />
                <span>{c.openFile}</span>
              </Button>
              <input
                ref={fileInputRef}
                type="file"
                className="hidden"
                accept=".docx,.pptx,.xlsx,.xlsm,.csv,.tsv,.doc,.xls,.ppt,.wps,.et,.dps,.rtf,.odt,.ods,.odp"
                onChange={handleFileChange}
              />

              <Button variant="default" disabled={!hasDoc} onClick={onExportPdf}>
                <FileDown />
                <span>{c.exportPdf}</span>
              </Button>
            </div>
          </div>

          {/* Crisp Supported Formats Strip */}
          <div className="mt-3.5 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border bg-[#fafbfd] px-3.5 py-2 text-xs">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-semibold text-slate-700">{c.fmtProduction}:</span>
                {[".docx", ".pptx", ".xlsx", ".xlsm", ".csv", ".tsv"].map((ext) => (
                  <Badge key={ext} variant="default" className="px-2 py-0 font-mono text-[11px]">
                    {ext}
                  </Badge>
                ))}
              </div>
              <Separator orientation="vertical" className="hidden h-3.5 sm:block" />
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-semibold text-slate-500">{c.fmtPreview}:</span>
                {[".wps", ".et", ".dps", ".doc", ".xls", ".ppt", ".rtf", ".odt", ".ods", ".odp"].map((ext) => (
                  <Badge key={ext} variant="outline" className="px-2 py-0 font-mono text-[11px]">
                    {ext}
                  </Badge>
                ))}
              </div>
              <Separator orientation="vertical" className="hidden h-3.5 lg:block" />
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-semibold text-emerald-700">{c.fmtOutput}:</span>
                {["SVG", "PNG", "Vector PDF 1.7"].map((out) => (
                  <Badge key={out} variant="success" className="px-2 py-0 text-[11px]">
                    {out}
                  </Badge>
                ))}
              </div>
            </div>

            <button
              type="button"
              onClick={onGoFormatsDoc}
              className="inline-flex shrink-0 cursor-pointer items-center gap-1 font-medium text-primary hover:underline"
            >
              <span>{c.fmtMatrixLink}</span>
              <ArrowUpRight className="size-3.5" />
            </button>
          </div>
        </div>

        {/* Hairline Master Frame with + Corner Crosshairs */}
        <div
          ref={frameRef}
          className={cn(
            "relative border border-border bg-white",
            isFullscreen && "flex h-screen flex-col border-0",
          )}
        >
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-top-[9px] sm:-left-[6px]">+</span>
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-top-[9px] sm:-right-[6px]">+</span>
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-bottom-[8px] sm:-left-[6px]">+</span>
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-bottom-[8px] sm:-right-[6px]">+</span>

          {/* Inner Univer Tab & Tool Bar */}
          <div className="flex min-h-[44px] flex-wrap items-center justify-between gap-2 border-b border-border bg-[#fafbfd]/90 px-3 sm:min-h-[48px] sm:gap-2.5 sm:px-4">
            <div className="flex items-center gap-1" role="tablist">
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "preview"}
                onClick={() => onChangeTab("preview")}
                className={cn(
                  "relative inline-flex h-[48px] cursor-pointer items-center gap-1.5 px-3 text-[12.5px] font-semibold transition-colors",
                  activeTab === "preview" ? "text-foreground" : "text-slate-400 hover:text-foreground",
                )}
              >
                <Play className="size-3.5" />
                <span>{c.livePreview}</span>
                {activeTab === "preview" && <span className="absolute inset-x-2.5 bottom-0 h-0.5 bg-foreground" />}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "code"}
                onClick={() => onChangeTab("code")}
                className={cn(
                  "relative inline-flex h-[48px] cursor-pointer items-center gap-1.5 px-3 text-[12.5px] font-semibold transition-colors",
                  activeTab === "code" ? "text-foreground" : "text-slate-400 hover:text-foreground",
                )}
              >
                <Code2 className="size-3.5" />
                <span>{c.integrationCode}</span>
                {activeTab === "code" && <span className="absolute inset-x-2.5 bottom-0 h-0.5 bg-foreground" />}
              </button>
            </div>

            {/* Format Switcher Pills + 3D Showcase Quick Entry */}
            <div className="flex flex-wrap items-center gap-1.5">
              <Tabs value={currentKind} onValueChange={(val) => onSelectFormat(val as SampleKind)}>
                <TabsList className="h-8">
                  {(["pptx", "xlsx", "docx", "csv"] as SampleKind[]).map((kind) => (
                    <TabsTrigger key={kind} value={kind} className="h-6.5 px-2.5 uppercase">
                      <span className={cn("inline-block size-1.5 rounded-full", DOT_COLORS[kind])} />
                      <span>{kind}</span>
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
              <Button
                variant={
                  activeSampleId === "oxpage-modern-showcase" || activeSampleId === "oxpage-modern-charts"
                    ? "secondary"
                    : "outline"
                }
                size="sm"
                onClick={onOpen3dShowcase}
                className="h-8 gap-1.5 px-2.5 text-xs font-semibold"
              >
                <Box className="size-3.5 text-primary" />
                <span>{lang === "zh" ? "3D / 气泡 / 股价图" : "3D & Bubble"}</span>
              </Button>
            </div>

            {/* Right Tools */}
            <div className="flex flex-wrap items-center gap-1.5 py-1.5">
              {timing && (
                <Badge variant="success" title={lang === "zh" ? "本地 WASM 流式首屏与单页渲染耗时" : "Local WASM first-page & render latency"}>
                  {timing.openMs !== null
                    ? (lang === "zh"
                        ? `首屏 ${timing.openMs} ms · 渲染 ${timing.renderMs} ms`
                        : `1st-page ${timing.openMs} ms · Render ${timing.renderMs} ms`)
                    : c.speedRender(timing.renderMs)}
                </Badge>
              )}

              {canSyncSystemFonts && (
                <div className="relative">
                  <Tooltip>
                    <TooltipTrigger asChild>
                      <Button
                        variant={systemFontState === "synced" ? "secondary" : "outline"}
                        size="sm"
                        disabled={systemFontState === "syncing"}
                        onClick={onSyncSystemFonts}
                        className={cn(
                          "relative",
                          systemFontState === "synced"
                            ? "border-emerald-200 bg-emerald-50/80 text-emerald-700 hover:bg-emerald-100/70"
                            : "border-primary/40 bg-primary/8 text-primary shadow-xs hover:bg-primary/14 hover:text-primary",
                        )}
                      >
                        {systemFontState !== "synced" && systemFontState !== "syncing" && (
                          <span className="pointer-events-none absolute -top-1 -right-1 flex size-2.5">
                            <span className="absolute inline-flex size-full animate-ping rounded-full bg-primary opacity-75" />
                            <span className="relative inline-flex size-2.5 rounded-full bg-primary" />
                          </span>
                        )}
                        {systemFontState === "syncing" ? (
                          <Loader2 className="animate-spin" />
                        ) : systemFontState === "synced" ? (
                          <Check className="text-emerald-600" />
                        ) : (
                          <Sparkles className="size-3.5" />
                        )}
                        <span>
                          {systemFontState === "syncing"
                            ? c.systemFontsSyncing
                            : systemFontState === "synced"
                              ? c.systemFontsDone(syncedFontSummary?.count ?? 0)
                              : c.systemFonts}
                        </span>
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent className="max-w-[320px]">
                      {systemFontState === "synced"
                        ? c.systemFontsSyncedTip(syncedFontSummary?.families ?? [])
                        : c.systemFontsTitle}
                    </TooltipContent>
                  </Tooltip>

                  {/* Anchored First-Visit Coachmark Popover pointing directly at the button (desktop preview only) */}
                  {showCoachmark && activeTab === "preview" && (
                    <div
                      role="status"
                      className="absolute right-0 top-full z-30 mt-3 hidden w-[310px] rounded-xl border border-primary/25 bg-slate-900 p-3.5 text-left text-white shadow-xl shadow-slate-900/25 md:block"
                    >
                      <span className="pointer-events-none absolute -top-1.5 right-6 size-3 rotate-45 border-t border-l border-primary/25 bg-slate-900" />
                      <div className="flex items-start justify-between gap-2">
                        <span className="inline-flex items-center gap-1 rounded-full bg-primary/25 px-2 py-0.5 text-[11px] font-semibold text-blue-200">
                          <Sparkles className="size-3" />
                          {c.coachBadge}
                        </span>
                        <button
                          type="button"
                          onClick={onDismissCoachmark}
                          aria-label={c.dismiss}
                          className="cursor-pointer rounded p-0.5 text-slate-400 transition-colors hover:text-white"
                        >
                          <X className="size-3.5" />
                        </button>
                      </div>
                      <p className="mt-2 text-xs leading-relaxed text-slate-200">
                        {c.coachBody}
                      </p>
                      <div className="mt-3 flex items-center justify-end gap-2">
                        <button
                          type="button"
                          onClick={onDismissCoachmark}
                          className="cursor-pointer px-2 py-1 text-xs text-slate-400 transition-colors hover:text-white"
                        >
                          {c.coachGotIt}
                        </button>
                        <Button
                          variant="default"
                          size="sm"
                          onClick={onSyncSystemFonts}
                          className="h-7 px-3 text-xs font-semibold"
                        >
                          <MonitorDown className="size-3.5" />
                          <span>{c.coachSyncNow}</span>
                        </Button>
                      </div>
                    </div>
                  )}
                </div>
              )}

              <Tooltip>
                <TooltipTrigger asChild>
                  <Button variant="ghost" size="sm" onClick={() => fontInputRef.current?.click()}>
                    <Type />
                    <span>{fontFaceCount > 0 ? `${c.fonts} (${fontFaceCount})` : c.fonts}</span>
                  </Button>
                </TooltipTrigger>
                <TooltipContent>{c.fontTitle}</TooltipContent>
              </Tooltip>
              <input
                ref={fontInputRef}
                type="file"
                className="hidden"
                accept=".ttf,.otf,.ttc"
                multiple
                onChange={handleFontChange}
              />

              <Button variant="ghost" size="sm" disabled={!hasDoc} onClick={onExportPng}>
                <ImageDown />
                <span>{c.pngLabel}</span>
              </Button>

              <Button variant="ghost" size="sm" onClick={() => onToggleFullscreen(frameRef.current)}>
                {isFullscreen ? <Minimize2 /> : <Maximize2 />}
                <span>{isFullscreen ? c.exitFullscreen : c.fullscreen}</span>
              </Button>
            </div>
          </div>

          {/* Smart Contextual Font Action Banner (shown for local user files, or after user clicks Sync OS Fonts) */}
          {activeTab === "preview" && (!activeEntry || fontActionFeedback) && hasDoc && !fontBannerDismissed && (
            <div
              className={cn(
                "flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-b px-4 py-2 text-xs",
                systemFontState === "synced"
                  ? "border-emerald-200/80 bg-emerald-50/70 text-emerald-900"
                  : systemFontState === "denied" || systemFontState === "empty"
                    ? "border-amber-200/80 bg-amber-50/70 text-amber-950"
                    : "border-primary/15 bg-primary/[0.045] text-slate-800",
              )}
            >
              <div className="flex min-w-0 flex-1 items-center gap-2">
                {systemFontState === "synced" ? (
                  <Check className="size-4 shrink-0 text-emerald-600" />
                ) : systemFontState === "syncing" ? (
                  <Loader2 className="size-4 shrink-0 animate-spin text-primary" />
                ) : (
                  <Sparkles className="size-4 shrink-0 text-primary" />
                )}
                <p className="m-0 min-w-0 leading-5">
                  {systemFontState === "synced" ? (
                    <span className="font-medium">
                      {c.bannerSyncedDesc(
                        syncedFontSummary?.count ?? 0,
                        syncedFontSummary?.families ?? [],
                      )}
                    </span>
                  ) : systemFontState === "denied" ? (
                    <span>{c.bannerDeniedDesc}</span>
                  ) : systemFontState === "empty" ? (
                    <span>{c.bannerEmptyDesc}</span>
                  ) : canSyncSystemFonts ? (
                    <>
                      <strong className="font-semibold text-slate-900">{c.bannerPromptTitle}</strong>
                      <span className="text-slate-600">{c.bannerPromptDesc}</span>
                    </>
                  ) : (
                    <>
                      <strong className="font-semibold text-slate-900">{c.bannerFallbackTitle}</strong>
                      <span className="text-slate-600">{c.bannerFallbackDesc}</span>
                    </>
                  )}
                </p>
              </div>

              <div className="flex shrink-0 items-center gap-2">
                {systemFontState !== "synced" && canSyncSystemFonts && (
                  <Button
                    variant="default"
                    size="sm"
                    disabled={systemFontState === "syncing"}
                    onClick={onSyncSystemFonts}
                    className="h-7 px-2.5 text-xs"
                  >
                    {systemFontState === "syncing" ? (
                      <Loader2 className="size-3.5 animate-spin" />
                    ) : (
                      <MonitorDown className="size-3.5" />
                    )}
                    <span>
                      {systemFontState === "syncing" ? c.systemFontsSyncing : c.bannerPromptBtn}
                    </span>
                  </Button>
                )}

                {systemFontState !== "synced" && (
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => fontInputRef.current?.click()}
                    className="h-7 bg-white px-2.5 text-xs"
                  >
                    <Type className="size-3.5" />
                    <span>{c.bannerManualBtn}</span>
                  </Button>
                )}

                <Button
                  variant="ghost"
                  size="icon"
                  onClick={onDismissFontBanner}
                  aria-label={c.dismiss}
                  className="size-7 text-slate-400 hover:text-slate-700"
                >
                  <X className="size-3.5" />
                </Button>
              </div>
            </div>
          )}

          {/* Slim Spreadsheet Sub-bar (XLSX only) */}
          {activeTab === "preview" && docKind === "xlsx" && (
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border bg-white px-4 py-2">
              <div className="flex items-center gap-2">
                {sheetNames.length > 0 && (
                  <Tabs
                    value={sheetMode === "viewport" ? String(currentSheet) : "all-sheets"}
                    onValueChange={(v) => {
                      if (v === "all-sheets") return;
                      onSelectSheet(Number(v));
                      onChangeSheetMode("viewport");
                    }}
                  >
                    <TabsList className="h-7.5">
                      {sheetNames.map((name, idx) => (
                        <TabsTrigger key={name} value={String(idx)} className="h-6 px-2.5 text-[11.5px]">
                          {name}
                        </TabsTrigger>
                      ))}
                    </TabsList>
                  </Tabs>
                )}
              </div>

              <Tabs value={sheetMode} onValueChange={(v) => onChangeSheetMode(v as "print" | "viewport")}>
                <TabsList className="h-7.5">
                  <TabsTrigger value="print" className="h-6 px-2.5 text-[11.5px]">
                    {c.pages}
                  </TabsTrigger>
                  <TabsTrigger value="viewport" className="h-6 px-2.5 text-[11.5px]">
                    {c.viewport}
                  </TabsTrigger>
                </TabsList>
              </Tabs>
            </div>
          )}

          {/* Tab A: Live WASM Canvas */}
          {activeTab === "preview" ? (
            <div
              className={cn(
                "relative flex flex-col bg-[#f4f6fa] md:flex-row",
                isFullscreen
                  ? "min-h-0 flex-1"
                  : "md:h-[clamp(620px,calc(100vh-215px),880px)] md:min-h-[580px]",
              )}
            >
              {showThumbRail && (
                <ScrollArea className="hidden w-[180px] shrink-0 border-r border-border bg-white lg:block">
                  <div className="flex flex-col gap-2.5 p-3">
                    {Array.from({ length: pageCount }, (_, idx) => (
                      <LazyThumbnailItem
                        key={`${activeFilename}-${idx}`}
                        pageIndex={idx}
                        active={idx === currentPage}
                        svgHtml={thumbnails[idx]}
                        label={docKind === "pptx" ? c.slideWord(idx + 1) : c.pageWord(idx + 1)}
                        onSelect={() => onSelectPage(idx)}
                        onVisible={onRequestThumbnail}
                      />
                    ))}
                  </div>
                </ScrollArea>
              )}

              <div className="relative flex min-h-[210px] min-w-0 flex-1 flex-col items-center overflow-auto px-3 pt-3 pb-3 md:min-h-0 md:px-7 md:pt-7 md:pb-24">
                {passwordPrompt ? (
                  <div className="m-auto w-full max-w-[420px] rounded-2xl border border-border bg-white p-6 shadow-xl shadow-slate-900/10">
                    <div className="mb-3 flex size-10 items-center justify-center rounded-xl bg-primary/10 text-primary">
                      <Lock className="size-5" />
                    </div>
                    <h3 className="text-base font-bold text-foreground">
                      {lang === "zh" ? "文档受打开密码保护" : "Password-Protected Document"}
                    </h3>
                    <p className="mt-1 text-xs leading-relaxed text-slate-500">
                      {lang === "zh"
                        ? `文件「${passwordPrompt.filename}」将在浏览器 WebAssembly 沙箱内 100% 本地离线解密，原始文件与密码均不会上传任何服务器。`
                        : `"${passwordPrompt.filename}" will be decrypted 100% locally inside your browser's WebAssembly sandbox — zero bytes leave your device.`}
                    </p>
                    <form
                      className="mt-4 space-y-3"
                      onSubmit={(e) => {
                        e.preventDefault();
                        if (!pwdInput.trim()) return;
                        onSubmitPassword(pwdInput);
                      }}
                    >
                      <input
                        type="password"
                        autoFocus
                        value={pwdInput}
                        onChange={(e) => setPwdInput(e.target.value)}
                        placeholder={lang === "zh" ? "请输入文档打开密码" : "Enter document password"}
                        className="h-9.5 w-full rounded-lg border border-border bg-white px-3 text-sm text-foreground outline-none transition-colors focus:border-primary focus:ring-2 focus:ring-primary/20"
                      />
                      {passwordPrompt.invalidAttempt && (
                        <p className="text-xs font-medium text-red-600" role="alert">
                          {lang === "zh" ? "密码错误，请重新输入。" : "Invalid password. Please try again."}
                        </p>
                      )}
                      <div className="flex items-center justify-end gap-2">
                        <Button type="button" variant="outline" size="sm" onClick={onCancelPassword}>
                          {lang === "zh" ? "取消" : "Cancel"}
                        </Button>
                        <Button type="submit" variant="default" size="sm" disabled={!pwdInput.trim()}>
                          {lang === "zh" ? "本地解密预览" : "Decrypt Locally"}
                        </Button>
                      </div>
                    </form>
                  </div>
                ) : unsupportedNotice ? (
                  <div className="m-auto w-full max-w-[500px] rounded-2xl border border-primary/20 bg-white p-6 text-left shadow-xl shadow-slate-900/10">
                    <div className="flex items-start justify-between gap-3">
                      <Badge variant="default" className="font-mono text-[11px] uppercase">
                        {unsupportedNotice.ext} · {lang === "zh" ? "仅支持导出，不解析输入" : "Export Only · Not an Input Format"}
                      </Badge>
                      <button
                        type="button"
                        onClick={onDismissUnsupportedNotice}
                        aria-label={c.dismiss}
                        className="cursor-pointer rounded p-1 text-slate-400 transition-colors hover:bg-secondary hover:text-slate-700"
                      >
                        <X className="size-4" />
                      </button>
                    </div>
                    <h3 className="mt-3 text-[16.5px] font-bold tracking-tight text-foreground">
                      {lang === "zh"
                        ? "oxpage 开源版专注 Office 渲染与矢量 PDF 1.7 导出"
                        : "oxpage Open Source Focuses on Office Rendering & PDF 1.7 Export"}
                    </h3>
                    <p className="mt-2 text-[13px] leading-relaxed text-slate-600">
                      {lang === "zh"
                        ? `您选择的文件「${unsupportedNotice.filename}」为 ${unsupportedNotice.ext.toUpperCase()} 格式。oxpage 开源内核支持将 16 种 Office / 表格 / WPS / 旧版 / RTF / ODF 文档渲染为 SVG / PNG 并导出矢量 PDF 1.7，不包含 ${unsupportedNotice.ext.toUpperCase()} 输入解析器。`
                        : `"${unsupportedNotice.filename}" is a ${unsupportedNotice.ext.toUpperCase()} file. The open-source oxpage engine renders 16 Office / Spreadsheet / WPS / Legacy / RTF / ODF formats to SVG, PNG, and vector PDF 1.7, and does not parse ${unsupportedNotice.ext.toUpperCase()} input.`}
                    </p>
                    <p className="mt-2 text-[12.5px] leading-relaxed text-slate-500">
                      {lang === "zh"
                        ? "如需在内网服务端一站式预览 PDF（PDFium）/ OFD / CAD 与全格式 Office，并支持防下载水印与全端 1:1 字体，可了解企业离线版。"
                        : "Need unified server-side preview for PDF (PDFium), OFD, CAD, and Office with anti-download watermarks and 1:1 OS fonts? Check out Enterprise Offline."}
                    </p>
                    <div className="mt-5 flex flex-wrap items-center gap-2">
                      <Button variant="default" size="sm" onClick={onGoEnterprise}>
                        <span>{lang === "zh" ? "查看企业离线版（支持 PDF / OFD）" : "Explore Enterprise Offline (PDF / OFD)"}</span>
                        <ArrowUpRight className="size-3.5" />
                      </Button>
                      <Button variant="outline" size="sm" onClick={() => fileInputRef.current?.click()}>
                        <FolderOpen className="size-3.5" />
                        <span>{lang === "zh" ? "打开 Office 文件" : "Open Office File"}</span>
                      </Button>
                      <Button variant="ghost" size="sm" onClick={onDismissUnsupportedNotice}>
                        <span>{lang === "zh" ? "返回当前演示" : "Back to Preview"}</span>
                      </Button>
                    </div>
                  </div>
                ) : loadingMessage || errorMessage ? (
                  <div
                    className={cn(
                      "m-auto rounded-xl border bg-white/95 px-6 py-4 text-[13.5px] shadow-xs",
                      errorMessage ? "border-red-200 text-red-600" : "border-border text-slate-600",
                    )}
                  >
                    {errorMessage ?? loadingMessage}
                  </div>
                ) : (
                  <div
                    className="stage-svg-host w-full max-w-full shrink-0 origin-top rounded-lg border border-slate-900/8 bg-white shadow-xl shadow-slate-900/10 sm:w-auto"
                    style={{ transform: `scale(${zoom})` }}
                    dangerouslySetInnerHTML={{ __html: svgHtml }}
                  />
                )}
              </div>

              {/* Floating Glass Bottom Dock (compact inline below page on mobile, floating overlay on desktop) */}
              {hasDoc && (
                <div className="z-10 mx-auto mb-3 mt-1 flex h-9.5 w-fit items-center gap-1 rounded-full border border-border bg-white/94 px-2 shadow-md shadow-slate-900/10 backdrop-blur-md md:absolute md:bottom-4 md:left-1/2 md:m-0 md:-translate-x-1/2 md:shadow-lg">
                  <Button
                    variant="ghost"
                    size="icon"
                    disabled={isViewport || currentPage <= 0}
                    onClick={() => onSelectPage(Math.max(0, currentPage - 1))}
                    aria-label="Previous page"
                  >
                    <ChevronLeft />
                  </Button>
                  <span className="min-w-[58px] text-center text-xs font-semibold tabular-nums text-slate-600">
                    {isViewport ? c.sheetWord(currentSheet + 1) : `${currentPage + 1} / ${pageCount}`}
                  </span>
                  <Button
                    variant="ghost"
                    size="icon"
                    disabled={isViewport || currentPage + 1 >= pageCount}
                    onClick={() => onSelectPage(Math.min(pageCount - 1, currentPage + 1))}
                    aria-label="Next page"
                  >
                    <ChevronRight />
                  </Button>

                  <Separator orientation="vertical" className="mx-1 h-4" />

                  <Button
                    variant="ghost"
                    size="icon"
                    disabled={zoom <= 0.5}
                    onClick={() => onZoomChange(Math.max(0.5, Number((zoom - 0.15).toFixed(2))))}
                    aria-label="Zoom out"
                  >
                    <Minus />
                  </Button>
                  <span className="min-w-[46px] text-center text-xs font-semibold tabular-nums text-slate-600">
                    {Math.round(zoom * 100)}%
                  </span>
                  <Button
                    variant="ghost"
                    size="icon"
                    disabled={zoom >= 2.2}
                    onClick={() => onZoomChange(Math.min(2.2, Number((zoom + 0.15).toFixed(2))))}
                    aria-label="Zoom in"
                  >
                    <Plus />
                  </Button>
                </div>
              )}
            </div>
          ) : (
            <div
              className={cn(
                "flex bg-[#0d1117]",
                isFullscreen
                  ? "min-h-0 flex-1"
                  : "h-[clamp(400px,62vh,560px)] min-h-[380px] md:h-[clamp(620px,calc(100vh-215px),880px)] md:min-h-[580px]",
              )}
            >
              <CodeCard
                fill
                tabs={getSnippetForFile(activeFilename || `oxpage-launch-deck-${lang}.pptx`, lang)}
                lang={lang}
                headerAction={
                  <button
                    type="button"
                    onClick={onGoFrameworksDoc}
                    className="hidden cursor-pointer items-center gap-1 rounded-md border border-blue-400/25 bg-blue-500/12 px-2.5 py-1 text-[11.5px] font-medium text-blue-300 transition-colors hover:bg-blue-500/22 sm:inline-flex"
                  >
                    <span>{lang === "zh" ? "完整框架集成指南" : "Full Framework Guides"}</span>
                    <ArrowUpRight className="size-3" />
                  </button>
                }
              />
            </div>
          )}
        </div>

        {/* Compact Pure-WASM Boundaries Bar */}
        <div className="mt-4 rounded-xl border border-border bg-[#fafbfd] px-4 py-3 text-xs text-slate-600">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1.5 font-semibold text-slate-800">
              <Info className="size-3.5 shrink-0 text-amber-600" />
              <span>{c.notesTitle}</span>
            </div>
            <div className="flex flex-wrap items-center gap-3">
              {canSyncSystemFonts && (
                <button
                  type="button"
                  disabled={systemFontState === "syncing"}
                  onClick={onSyncSystemFonts}
                  className="inline-flex cursor-pointer items-center gap-1 font-medium text-primary hover:underline"
                >
                  <span>{c.noteSystemFontAction}</span>
                </button>
              )}
              <button
                type="button"
                onClick={() => fontInputRef.current?.click()}
                className="inline-flex cursor-pointer items-center gap-1 font-medium text-slate-600 hover:text-primary hover:underline"
              >
                <span>{c.noteFontAction}</span>
              </button>
              <button
                type="button"
                onClick={onGoEnterprise}
                className="inline-flex shrink-0 cursor-pointer items-center gap-1 font-semibold text-primary hover:underline"
              >
                <span>{c.entCardCta}</span>
                <ArrowUpRight className="size-3.5" />
              </button>
            </div>
          </div>
          <div className="mt-2.5 grid gap-x-5 gap-y-2 sm:grid-cols-2 lg:grid-cols-4">
            <div className="leading-relaxed">
              <span className="font-semibold text-slate-800">{c.noteFontTitle}{lang === "zh" ? "：" : ": "}</span>
              <span>{c.noteFontBody}</span>
            </div>
            <div className="leading-relaxed">
              <span className="font-semibold text-slate-800">{c.notePerfTitle}{lang === "zh" ? "：" : ": "}</span>
              <span>{c.notePerfBody}</span>
            </div>
            <div className="leading-relaxed">
              <span className="font-semibold text-slate-800">{c.noteSecTitle}{lang === "zh" ? "：" : ": "}</span>
              <span>{c.noteSecBody}</span>
            </div>
            <div className="leading-relaxed">
              <span className="font-semibold text-slate-800">{c.noteScaleTitle}{lang === "zh" ? "：" : ": "}</span>
              <span>{c.noteScaleBody}</span>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}

interface LazyThumbnailItemProps {
  pageIndex: number;
  active: boolean;
  svgHtml?: string;
  label: string;
  onSelect: () => void;
  onVisible: (pageIndex: number) => void;
}

function LazyThumbnailItem({
  pageIndex,
  active,
  svgHtml,
  label,
  onSelect,
  onVisible,
}: LazyThumbnailItemProps) {
  const btnRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (svgHtml !== undefined) return;
    const el = btnRef.current;
    if (!el || typeof IntersectionObserver === "undefined") {
      onVisible(pageIndex);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          onVisible(pageIndex);
          observer.disconnect();
        }
      },
      { rootMargin: "320px 0px" },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [pageIndex, svgHtml, onVisible]);

  useEffect(() => {
    if (active && btnRef.current) {
      btnRef.current.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }
  }, [active]);

  return (
    <button
      ref={btnRef}
      type="button"
      onClick={onSelect}
      className={cn(
        "cursor-pointer rounded-lg border-[1.5px] bg-secondary p-1.5 text-left transition-all",
        active
          ? "border-primary ring-2 ring-primary/15"
          : "border-border hover:border-slate-300",
      )}
    >
      {svgHtml !== undefined ? (
        <div
          className="thumb-svg-host flex items-center justify-center overflow-hidden rounded border border-slate-900/5 bg-white"
          dangerouslySetInnerHTML={{ __html: svgHtml }}
        />
      ) : (
        <div className="flex h-[84px] items-center justify-center rounded border border-slate-900/5 bg-white text-[11px] font-medium text-slate-300">
          {pageIndex + 1}
        </div>
      )}
      <div className="mt-1.5 text-center text-[11px] font-semibold text-slate-600">
        {label}
      </div>
    </button>
  );
}
