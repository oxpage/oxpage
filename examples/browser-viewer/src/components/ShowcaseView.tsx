import { useState } from "react";
import { Download, Play } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { getLocalizedCatalog, type SampleKind } from "@/data/catalog";
import { UI_COPY, type Lang } from "@/data/i18n";
import { assetUrl } from "@/lib/assets";
import { cn } from "@/lib/utils";

const DOT_COLORS: Record<SampleKind, string> = {
  pptx: "bg-amber-500",
  xlsx: "bg-emerald-500",
  docx: "bg-primary",
  csv: "bg-indigo-500",
};

type ShowcaseFilter = "all" | SampleKind;

interface ShowcaseViewProps {
  lang: Lang;
  onOpenSample: (sampleId: string) => void;
}

export function ShowcaseView({ lang, onOpenSample }: ShowcaseViewProps) {
  const [filter, setFilter] = useState<ShowcaseFilter>("all");
  const c = UI_COPY[lang];
  const localized = getLocalizedCatalog(lang);

  const formatCats: { id: ShowcaseFilter; label: string; count: number }[] = [
    { id: "all", label: c.allCat, count: localized.length },
    { id: "pptx", label: c.catPptx, count: localized.filter((i) => i.kind === "pptx").length },
    { id: "xlsx", label: c.catXlsx, count: localized.filter((i) => i.kind === "xlsx").length },
    { id: "docx", label: c.catDocx, count: localized.filter((i) => i.kind === "docx").length },
    { id: "csv", label: c.catCsv, count: localized.filter((i) => i.kind === "csv").length },
  ];

  const visibleItems = localized.filter((item) => filter === "all" || item.kind === filter);

  return (
    <section>
      {/* Univer-style Folio Grid Hero */}
      <div className="folio-grid border-b border-border py-8 text-center sm:py-12">
        <div className="mx-auto max-w-[1280px] px-4 sm:px-6">
          <Badge variant="outline" className="px-3.5 py-1 text-xs font-medium text-slate-600">
            {c.scBadge}
          </Badge>
          <h1 className="mt-3 text-[26px] leading-tight font-bold tracking-tight text-foreground sm:mt-4 sm:text-[36px]">{c.scTitle}</h1>
          <p className="mx-auto mt-2.5 max-w-[640px] text-[13.5px] leading-6 text-slate-500 sm:mt-3 sm:text-[14.5px] sm:leading-7">{c.scSub}</p>
          <div className="mt-5 flex flex-wrap items-center justify-center gap-2 text-xs">
            {[".docx", ".pptx", ".xlsx / .xlsm", ".csv / .tsv", ".wps / .et / .dps", ".doc / .xls / .ppt", ".rtf / .odt / .ods / .odp"].map(
              (f) => (
                <Badge key={f} variant="outline" className="bg-white/90 font-mono text-[11px]">
                  {f}
                </Badge>
              ),
            )}
            <span className="px-1 text-slate-400">→</span>
            <Badge variant="success" className="text-[11px]">
              SVG · PNG · Vector PDF 1.7
            </Badge>
          </div>
        </div>
      </div>

      <div className="mx-auto max-w-[1280px] px-4 pt-6 sm:px-6 sm:pt-8">
        <div className="relative border border-border bg-white">
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-top-[9px] sm:-left-[6px]">+</span>
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-top-[9px] sm:-right-[6px]">+</span>
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-bottom-[8px] sm:-left-[6px]">+</span>
          <span className="pointer-events-none hidden select-none font-mono text-sm leading-none text-slate-300 sm:block sm:absolute sm:-bottom-[8px] sm:-right-[6px]">+</span>

          <div className="grid grid-cols-1 md:grid-cols-[236px_minmax(0,1fr)]">
            {/* Left Category Rail (Format Filter Only; Language Automatically Follows EN / 中文) */}
            <aside className="flex flex-row gap-1 overflow-x-auto border-b border-border p-4 md:flex-col md:border-r md:border-b-0">
              <div className="mb-1 hidden px-2.5 text-[11px] font-bold tracking-wider uppercase text-slate-400 md:block">
                {c.catGroupFormat}
              </div>
              {formatCats.map((cat) => (
                <button
                  key={cat.id}
                  type="button"
                  onClick={() => setFilter(cat.id)}
                  className={cn(
                    "flex shrink-0 cursor-pointer items-center justify-between gap-2 rounded-lg px-3 py-2 text-[13px] font-medium transition-colors",
                    filter === cat.id
                      ? "bg-[#eef2f8] font-semibold text-foreground"
                      : "text-slate-600 hover:bg-secondary hover:text-foreground",
                  )}
                >
                  <span>{cat.label}</span>
                  <span className="font-mono text-[11px] opacity-60">{cat.count}</span>
                </button>
              ))}
            </aside>

            {/* Right 2-Column Univer Card Grid */}
            <div className="grid grid-cols-1 md:grid-cols-2">
              {visibleItems.map((item, idx) => {
                const info = item[lang];
                return (
                  <article
                    key={item.id}
                    className={cn(
                      "group flex flex-col border-b border-border bg-white p-4 transition-colors hover:bg-[#fafbfd] sm:p-6",
                      idx % 2 === 0 && "md:border-r",
                    )}
                  >
                    <button
                      type="button"
                      onClick={() => onOpenSample(item.id)}
                      className="aspect-[16/10] w-full cursor-pointer overflow-hidden rounded-xl border border-border bg-secondary text-left"
                    >
                      <img
                        src={assetUrl(item.thumb)}
                        alt={info.title}
                        loading="lazy"
                        className="h-full w-full object-cover object-top transition-transform duration-300 group-hover:scale-[1.025]"
                      />
                    </button>

                    <div className="mt-4 flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-primary">
                        <span className={cn("size-1.5 rounded-full", DOT_COLORS[item.kind])} />
                        {info.catLabel}
                      </span>
                      <span className="font-mono text-[11.5px] text-slate-400">{item.pagesLabel[lang]}</span>
                    </div>

                    <h2 className="mt-1.5 text-[16px] font-semibold tracking-tight text-foreground">{info.title}</h2>
                    <p className="mt-1.5 flex-1 text-[13px] leading-relaxed text-slate-500">{info.desc}</p>

                    <div className="mt-4 flex items-center justify-between gap-3 border-t border-border pt-3">
                      <code className="truncate font-mono text-[11.5px] text-slate-400">{item.file}</code>
                      <div className="flex shrink-0 items-center gap-1.5">
                        <Button variant="ghost" size="sm" asChild>
                          <a href={assetUrl(`samples/${item.file}`)} download={item.file}>
                            <Download />
                            <span>{c.btnDownload}</span>
                          </a>
                        </Button>
                        <Button variant="default" size="sm" onClick={() => onOpenSample(item.id)}>
                          <Play />
                          <span>{c.btnPreview}</span>
                        </Button>
                      </div>
                    </div>
                  </article>
                );
              })}
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
