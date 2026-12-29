import { useState } from "react";
import { Download, Play } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { getOrderedCatalog, type SampleKind } from "@/data/catalog";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

const DOT_COLORS: Record<SampleKind, string> = {
  pptx: "bg-amber-500",
  xlsx: "bg-emerald-500",
  docx: "bg-primary",
  csv: "bg-indigo-500",
};

type ShowcaseFilter = "all" | SampleKind | "zh" | "en";

interface ShowcaseViewProps {
  lang: Lang;
  onOpenSample: (sampleId: string) => void;
}

export function ShowcaseView({ lang, onOpenSample }: ShowcaseViewProps) {
  const [filter, setFilter] = useState<ShowcaseFilter>("all");
  const c = UI_COPY[lang];
  const ordered = getOrderedCatalog(lang);

  const formatCats: { id: ShowcaseFilter; label: string; count: number }[] = [
    { id: "all", label: c.allCat, count: ordered.length },
    { id: "pptx", label: c.catPptx, count: ordered.filter((i) => i.kind === "pptx").length },
    { id: "xlsx", label: c.catXlsx, count: ordered.filter((i) => i.kind === "xlsx").length },
    { id: "docx", label: c.catDocx, count: ordered.filter((i) => i.kind === "docx").length },
    { id: "csv", label: c.catCsv, count: ordered.filter((i) => i.kind === "csv").length },
  ];

  const editionCats: { id: ShowcaseFilter; label: string; count: number }[] = [
    { id: "zh", label: c.catZh, count: ordered.filter((i) => i.edition === "zh" || i.edition === "all").length },
    { id: "en", label: c.catEn, count: ordered.filter((i) => i.edition === "en" || i.edition === "all").length },
  ];

  const visibleItems = ordered.filter((item) => {
    if (filter === "all") return true;
    if (filter === "zh" || filter === "en") return item.edition === filter || item.edition === "all";
    return item.kind === filter;
  });

  return (
    <section>
      {/* Univer-style Folio Grid Hero */}
      <div className="folio-grid border-b border-border py-12 text-center">
        <div className="mx-auto max-w-[1280px] px-6">
          <Badge variant="outline" className="px-3.5 py-1 text-xs font-medium text-slate-600">
            {c.scBadge}
          </Badge>
          <h1 className="mt-4 text-[36px] font-bold tracking-tight text-foreground">{c.scTitle}</h1>
          <p className="mx-auto mt-3 max-w-[640px] text-[14.5px] leading-7 text-slate-500">{c.scSub}</p>
          <div className="mt-5 flex flex-wrap items-center justify-center gap-2 text-xs">
            {[".docx", ".pptx", ".xlsx / .xlsm", ".csv / .tsv", ".wps / .et / .dps", ".doc / .xls / .ppt"].map((f) => (
              <Badge key={f} variant="outline" className="bg-white/90 font-mono text-[11px]">
                {f}
              </Badge>
            ))}
            <span className="px-1 text-slate-400">→</span>
            <Badge variant="success" className="text-[11px]">
              SVG · PNG · Vector PDF 1.7
            </Badge>
          </div>
        </div>
      </div>

      <div className="mx-auto max-w-[1280px] px-6 pt-8">
        <div className="relative border border-border bg-white">
          <span className="pointer-events-none absolute -top-[9px] -left-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>
          <span className="pointer-events-none absolute -top-[9px] -right-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>
          <span className="pointer-events-none absolute -bottom-[8px] -left-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>
          <span className="pointer-events-none absolute -bottom-[8px] -right-[6px] select-none font-mono text-sm leading-none text-slate-300">+</span>

          <div className="grid grid-cols-1 md:grid-cols-[236px_minmax(0,1fr)]">
            {/* Left Category Rail */}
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

              <div className="mt-4 mb-1 hidden px-2.5 text-[11px] font-bold tracking-wider uppercase text-slate-400 md:block">
                {c.catGroupEdition}
              </div>
              {editionCats.map((cat) => (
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
                      "group flex flex-col border-b border-border bg-white p-6 transition-colors hover:bg-[#fafbfd]",
                      idx % 2 === 0 && "md:border-r",
                    )}
                  >
                    <button
                      type="button"
                      onClick={() => onOpenSample(item.id)}
                      className="aspect-[16/10] w-full cursor-pointer overflow-hidden rounded-xl border border-border bg-secondary text-left"
                    >
                      <img
                        src={item.thumb}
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
                          <a href={`./samples/${item.file}`} download={item.file}>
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
