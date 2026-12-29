import { useRef, type ChangeEvent } from "react";
import {
  ArrowRight,
  ChevronLeft,
  ChevronRight,
  Code2,
  Download,
  FileDown,
  FolderOpen,
  ImageDown,
  Maximize2,
  Minimize2,
  Minus,
  Play,
  Plus,
  Type,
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
  getOrderedCatalog,
  getSnippetForFile,
  type SampleKind,
} from "@/data/catalog";
import { UI_COPY, type Lang } from "@/data/i18n";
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
  thumbnails: string[];
  loadingMessage: string | null;
  errorMessage: string | null;
  timing: { openMs: string | null; renderMs: string } | null;
  fontFaceCount: number;
  isFullscreen: boolean;
  onToggleFullscreen: (el: HTMLElement | null) => void;
  onSelectFormat: (kind: SampleKind) => void;
  onSelectSample: (sampleId: string) => void;
  onOpenLocalFile: (file: File) => void;
  onLoadFonts: (files: FileList) => void;
  onExportPng: () => void;
  onExportPdf: () => void;
  onGoShowcase: () => void;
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
  loadingMessage,
  errorMessage,
  timing,
  fontFaceCount,
  isFullscreen,
  onToggleFullscreen,
  onSelectFormat,
  onSelectSample,
  onOpenLocalFile,
  onLoadFonts,
  onExportPng,
  onExportPdf,
  onGoShowcase,
}: PlaygroundViewProps) {
  const c = UI_COPY[lang];
  const frameRef = useRef<HTMLDivElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const fontInputRef = useRef<HTMLInputElement>(null);

  const activeEntry = SHOWCASE_CATALOG.find((item) => item.id === activeSampleId);
  const orderedUniqueSamples = getOrderedCatalog(lang).filter((item) => item.initialPage === 0);

  const hasDoc = pageCount > 0 && !loadingMessage && !errorMessage;
  const isViewport = docKind === "xlsx" && sheetMode === "viewport";
  const showThumbRail = hasDoc && pageCount > 1 && !isViewport && thumbnails.length > 1;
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
      <div className="mx-auto max-w-[1280px] px-6">
        {/* Univer-style Breadcrumb & Action Header */}
        <div className="pt-5 pb-4">
          <div className="flex items-center gap-1.5 text-xs text-slate-400">
            <button
              type="button"
              onClick={onGoShowcase}
              className="cursor-pointer text-slate-500 transition-colors hover:text-foreground"
            >
              {c.showcase}
            </button>
            <span>›</span>
            <span className="uppercase">{docKind || "PPTX"}</span>
            <span>›</span>
            <span className="font-medium text-foreground">{activeFilename || "oxdoc-launch-deck-zh.pptx"}</span>
          </div>

          <div className="mt-2.5 flex flex-wrap items-end justify-between gap-4">
            <div className="min-w-0 flex-1 basis-[420px]">
              <h1 className="m-0 text-[26px] font-bold tracking-tight text-foreground">
                {activeEntry ? activeEntry[lang].title : activeFilename || c.playground}
              </h1>
              <p className="mt-1.5 text-[13.5px] leading-relaxed text-slate-500">
                {activeEntry ? activeEntry[lang].desc : c.localDesc}
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {activeEntry && (
                <Button variant="outline" asChild>
                  <a href={`./samples/${activeEntry.file}`} download={activeEntry.file}>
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
                accept=".docx,.pptx,.xlsx,.csv,.tsv,.doc,.xls,.ppt,.wps,.et,.dps"
                onChange={handleFileChange}
              />

              <Button variant="default" disabled={!hasDoc} onClick={onExportPdf}>
                <FileDown />
                <span>{c.exportPdf}</span>
              </Button>
            </div>
          </div>
        </div>

        {/* Hairline Master Frame with + Corner Crosshairs */}
        <div ref={frameRef} className="relative border border-border bg-white">
          <span className="pointer-events-none absolute -top-[9px] -left-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>
          <span className="pointer-events-none absolute -top-[9px] -right-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>
          <span className="pointer-events-none absolute -bottom-[8px] -left-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>
          <span className="pointer-events-none absolute -bottom-[8px] -right-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>

          {/* Inner Univer Tab & Tool Bar */}
          <div className="flex min-h-[48px] flex-wrap items-center justify-between gap-2.5 border-b border-border bg-[#fafbfd]/90 px-4">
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

            {/* Format Switcher Pills */}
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

            {/* Right Tools */}
            <div className="flex flex-wrap items-center gap-1.5 py-1.5">
              {timing && (
                <Badge variant="success">
                  {timing.openMs !== null
                    ? c.speedBoth(timing.openMs, timing.renderMs)
                    : c.speedRender(timing.renderMs)}
                </Badge>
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
            <div className="relative flex h-[clamp(540px,calc(100vh-250px),740px)] min-h-[500px] bg-[#f4f6fa]">
              {showThumbRail && (
                <ScrollArea className="hidden w-[180px] shrink-0 border-r border-border bg-white lg:block">
                  <div className="flex flex-col gap-2.5 p-3">
                    {thumbnails.map((thumbSvg, idx) => (
                      <button
                        key={idx}
                        type="button"
                        onClick={() => onSelectPage(idx)}
                        className={cn(
                          "cursor-pointer rounded-lg border-[1.5px] bg-secondary p-1.5 text-left transition-all",
                          idx === currentPage
                            ? "border-primary ring-2 ring-primary/15"
                            : "border-border hover:border-slate-300",
                        )}
                      >
                        <div
                          className="thumb-svg-host flex items-center justify-center overflow-hidden rounded border border-slate-900/5 bg-white"
                          dangerouslySetInnerHTML={{ __html: thumbSvg }}
                        />
                        <div className="mt-1.5 text-center text-[11px] font-semibold text-slate-600">
                          {docKind === "pptx" ? c.slideWord(idx + 1) : c.pageWord(idx + 1)}
                        </div>
                      </button>
                    ))}
                  </div>
                </ScrollArea>
              )}

              <div className="relative flex min-w-0 flex-1 flex-col items-center overflow-auto px-7 pt-7 pb-20">
                {loadingMessage || errorMessage ? (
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
                    className="stage-svg-host max-w-full origin-top overflow-hidden rounded-lg border border-slate-900/8 bg-white shadow-xl shadow-slate-900/10"
                    style={{ transform: `scale(${zoom})` }}
                    dangerouslySetInnerHTML={{ __html: svgHtml }}
                  />
                )}
              </div>

              {/* Floating Glass Bottom Dock */}
              {hasDoc && (
                <div className="absolute bottom-4 left-1/2 z-10 flex h-9.5 -translate-x-1/2 items-center gap-1 rounded-full border border-border bg-white/94 px-2 shadow-lg shadow-slate-900/10 backdrop-blur-md">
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
            <div className="min-h-[500px] bg-[#fafbfd] p-7">
              <CodeCard
                tabs={getSnippetForFile(activeFilename || `oxdoc-launch-deck-${lang}.pptx`, lang)}
                lang={lang}
                className="mx-auto max-w-[840px]"
              />
            </div>
          )}
        </div>

        {/* All 7 Generated Templates 1-Click Strip */}
        <div className="mt-7">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-[15px] font-semibold tracking-tight text-foreground">{c.stripTitle}</h2>
              <p className="mt-0.5 text-xs text-slate-500">{c.stripSubtitle}</p>
            </div>
            <Button variant="ghost" size="sm" onClick={onGoShowcase}>
              <span>{c.stripViewAll}</span>
              <ArrowRight />
            </Button>
          </div>

          <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
            {orderedUniqueSamples.map((item) => {
              const info = item[lang];
              const isSelected = activeSampleId === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => {
                    onChangeTab("preview");
                    onSelectSample(item.id);
                  }}
                  className={cn(
                    "group flex cursor-pointer flex-col rounded-xl border bg-white p-3 text-left transition-all hover:-translate-y-0.5 hover:shadow-md hover:shadow-slate-900/5",
                    isSelected
                      ? "border-primary bg-[#fafcff] ring-2 ring-primary/14"
                      : "border-border hover:border-slate-300",
                  )}
                >
                  <div className="aspect-[16/10] w-full overflow-hidden rounded-lg border border-border bg-secondary">
                    <img
                      src={item.thumb}
                      alt={info.title}
                      loading="lazy"
                      className="h-full w-full object-cover object-top transition-transform duration-300 group-hover:scale-[1.03]"
                    />
                  </div>
                  <div className="mt-2.5 flex items-center justify-between gap-2 text-[11px]">
                    <span className="inline-flex items-center gap-1.5 font-semibold text-primary">
                      <span className={cn("size-1.5 rounded-full", DOT_COLORS[item.kind])} />
                      {info.catLabel}
                    </span>
                    <span className="font-mono text-slate-400">{item.pagesLabel[lang]}</span>
                  </div>
                  <div className="mt-1 line-clamp-1 text-[13px] font-semibold text-foreground">{info.title}</div>
                  <div className="mt-0.5 truncate font-mono text-[11px] text-slate-400">{item.file}</div>
                </button>
              );
            })}
          </div>
        </div>
      </div>
    </section>
  );
}
