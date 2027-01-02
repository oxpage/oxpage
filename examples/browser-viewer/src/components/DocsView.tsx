import { Fragment, useEffect, useState } from "react";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { CodeCard } from "@/components/CodeCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { DOCS_CONTENT } from "@/data/docs";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

function renderInlineCode(text: string) {
  if (!text.includes("`")) return text;
  const parts = text.split(/(`[^`]+`)/g);
  return parts.map((part, idx) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      return (
        <code
          key={idx}
          className="mx-0.5 rounded-md border border-border/80 bg-secondary/80 px-1.5 py-0.5 font-mono text-[0.86em] font-medium text-slate-800"
        >
          {part.slice(1, -1)}
        </code>
      );
    }
    return <Fragment key={idx}>{part}</Fragment>;
  });
}

interface DocsViewProps {
  lang: Lang;
  slug: string;
  onSelectDoc: (slug: string) => void;
  onOpenPlayground: () => void;
}

function isStatusHeader(header: string): boolean {
  return header === "状态" || header === "Status";
}

function isCodeListHeader(header: string): boolean {
  return (
    header === "扩展名" ||
    header === "Extensions" ||
    header === "后端" ||
    header === "Backend" ||
    header === "核心 Crate" ||
    header === "Crates"
  );
}

function isWideDescriptionHeader(header: string): boolean {
  return (
    header === "核心能力" ||
    header === "Capabilities" ||
    header === "Highlights" ||
    header === "说明" ||
    header === "Description" ||
    header === "职责" ||
    header === "Responsibility" ||
    header === "场景" ||
    header === "Use Cases"
  );
}

function renderStatusBadge(value: string) {
  const normalized = value.trim();
  if (normalized === "生产可用" || normalized === "Production") {
    return (
      <span className="inline-flex items-center gap-1.5 whitespace-nowrap rounded-full border border-emerald-200 bg-emerald-50 px-2.5 py-0.5 text-[11.5px] font-semibold text-emerald-700">
        <span className="size-1.5 rounded-full bg-emerald-500" />
        {normalized}
      </span>
    );
  }
  if (normalized === "三端共享" || normalized === "Shared") {
    return (
      <span className="inline-flex items-center gap-1.5 whitespace-nowrap rounded-full border border-blue-200 bg-blue-50 px-2.5 py-0.5 text-[11.5px] font-semibold text-primary">
        <span className="size-1.5 rounded-full bg-primary" />
        {normalized}
      </span>
    );
  }
  return (
    <span className="inline-flex items-center gap-1.5 whitespace-nowrap rounded-full border border-amber-200 bg-amber-50 px-2.5 py-0.5 text-[11.5px] font-semibold text-amber-800">
      <span className="size-1.5 rounded-full bg-amber-500" />
      {normalized}
    </span>
  );
}

function renderCodeTokens(cell: string) {
  const trimmed = cell.trim();
  // Split comma- or slash-separated file extensions into crisp inline chips
  if (trimmed.startsWith(".") && /^[.a-z0-9\u4e00-\u9fa5\s,/+]+$/i.test(trimmed)) {
    const tokens = trimmed
      .split(/[,/]/)
      .map((s) => s.trim())
      .filter(Boolean);
    return (
      <div className="flex flex-wrap gap-1">
        {tokens.map((tok) => (
          <code
            key={tok}
            className="whitespace-nowrap rounded-md border border-border bg-secondary/80 px-1.5 py-0.5 font-mono text-[11px] font-medium text-slate-700"
          >
            {tok}
          </code>
        ))}
      </div>
    );
  }
  return (
    <span className="break-words font-mono text-[11.5px] leading-relaxed text-slate-700">
      {cell}
    </span>
  );
}

export function DocsView({ lang, slug, onSelectDoc, onOpenPlayground }: DocsViewProps) {
  const bundle = DOCS_CONTENT[lang];
  const copy = UI_COPY[lang];
  const orderedPages = bundle.groups.flatMap((g) =>
    bundle.pages.filter((p) => p.group === g.id),
  );
  const pageIndex = Math.max(
    0,
    orderedPages.findIndex((p) => p.slug === slug),
  );
  const page = orderedPages[pageIndex] ?? orderedPages[0];
  const prevPage = pageIndex > 0 ? orderedPages[pageIndex - 1] : null;
  const nextPage = pageIndex + 1 < orderedPages.length ? orderedPages[pageIndex + 1] : null;

  const [activeSectionId, setActiveSectionId] = useState<string>(page.sections[0]?.id ?? "");

  useEffect(() => {
    setActiveSectionId(page.sections[0]?.id ?? "");
    if (typeof IntersectionObserver === "undefined") return;
    const ids = page.sections.map((s) => s.id);
    const elements = ids
      .map((id) => document.getElementById(`doc-${id}`))
      .filter((el): el is HTMLElement => el !== null);
    if (elements.length === 0) return;

    const observer = new IntersectionObserver(
      (entries) => {
        const visible = entries
          .filter((entry) => entry.isIntersecting)
          .sort((a, b) => a.boundingClientRect.top - b.boundingClientRect.top);
        if (visible[0]?.target.id) {
          setActiveSectionId(visible[0].target.id.replace(/^doc-/, ""));
        }
      },
      { rootMargin: "-90px 0px -65% 0px", threshold: 0 },
    );

    elements.forEach((el) => observer.observe(el));
    return () => observer.disconnect();
  }, [page]);

  return (
    <section>
      <div className="mx-auto max-w-[1280px] px-4 sm:px-6">
        <div className="grid grid-cols-1 gap-6 py-5 sm:gap-8 sm:py-8 md:grid-cols-[204px_minmax(0,1fr)] lg:grid-cols-[204px_minmax(0,1fr)_196px] lg:gap-7 xl:grid-cols-[224px_minmax(0,1fr)_216px] xl:gap-9">
          {/* Left Sticky Sidebar */}
          <aside className="border-b border-border pb-4 md:sticky md:top-[82px] md:self-start md:border-b-0 md:pb-0">
            {bundle.groups.map((group, gIdx) => (
              <div key={group.id} className={gIdx > 0 ? "mt-3.5 md:mt-5" : ""}>
                <div className="mb-1.5 px-1 text-[11px] font-bold tracking-wider uppercase text-slate-400 md:px-2.5">
                  {group.label}
                </div>
                <div className="flex flex-wrap gap-1 md:flex-col md:gap-0.5">
                  {bundle.pages
                    .filter((p) => p.group === group.id)
                    .map((p) => (
                      <button
                        key={p.slug}
                        type="button"
                        onClick={() => onSelectDoc(p.slug)}
                        className={cn(
                          "cursor-pointer rounded-lg px-2.5 py-1.5 text-left text-[13px] transition-colors md:w-full",
                          p.slug === page.slug
                            ? "bg-accent font-semibold text-primary"
                            : "bg-secondary/70 text-slate-600 hover:bg-secondary hover:text-foreground md:bg-transparent",
                        )}
                      >
                        {p.shortTitle}
                      </button>
                    ))}
                </div>
              </div>
            ))}
          </aside>

          {/* Center Article */}
          <article className="min-w-0">
            <header className="border-b border-border pb-4 sm:pb-5">
              <Badge>{page.badge}</Badge>
              <h1 className="mt-2.5 text-[24px] leading-tight font-bold tracking-tight text-foreground sm:mt-3 sm:text-[32px]">
                {page.title}
              </h1>
              <p className="mt-2 text-[14px] leading-6 text-slate-500 sm:mt-2.5 sm:text-[15px] sm:leading-7">
                {renderInlineCode(page.lead)}
              </p>
            </header>

            {page.sections.map((sec) => (
              <section key={sec.id} id={`doc-${sec.id}`} className="mt-9 scroll-mt-24">
                <h2 className="text-[20px] font-semibold tracking-tight text-foreground">
                  {renderInlineCode(sec.title)}
                </h2>

                {sec.paragraphs?.map((para, i) => (
                  <p key={i} className="mt-2.5 text-[14.5px] leading-7 text-slate-600">
                    {renderInlineCode(para)}
                  </p>
                ))}

                {sec.cards && sec.cards.length > 0 && (
                  <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2">
                    {sec.cards.map((card) => (
                      <button
                        key={card.slug}
                        type="button"
                        onClick={() => onSelectDoc(card.slug)}
                        className="group flex cursor-pointer flex-col items-start justify-between rounded-xl border border-border bg-white p-4 text-left transition-all hover:border-primary/45 hover:bg-accent/30"
                      >
                        <div className="w-full">
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-[14.5px] font-semibold text-foreground group-hover:text-primary">
                              {card.title}
                            </span>
                            <code className="shrink-0 rounded-md border border-border bg-secondary/80 px-1.5 py-0.5 font-mono text-[11px] font-medium text-primary">
                              {card.badge}
                            </code>
                          </div>
                          <p className="mt-1.5 text-[13px] leading-relaxed text-slate-500">
                            {renderInlineCode(card.description)}
                          </p>
                        </div>
                        <span className="mt-3 inline-flex items-center gap-1 text-[12px] font-semibold text-primary">
                          {lang === "zh" ? "查看集成指南" : "Read guide"}
                          <ArrowRight className="size-3.5 transition-transform group-hover:translate-x-0.5" />
                        </span>
                      </button>
                    ))}
                  </div>
                )}

                {sec.bullets && (
                  <ul className="mt-3 list-disc space-y-1.5 pl-5 text-[14px] leading-7 text-slate-600">
                    {sec.bullets.map((b, i) => (
                      <li key={i}>{renderInlineCode(b)}</li>
                    ))}
                  </ul>
                )}

                {sec.callout && (
                  <div className="my-4 rounded-xl border border-primary/22 bg-accent px-4 py-3.5 text-[13px] leading-relaxed text-foreground">
                    <strong className="mb-1 block text-primary">{renderInlineCode(sec.callout.title)}</strong>
                    <span>{renderInlineCode(sec.callout.body)}</span>
                  </div>
                )}

                {sec.table && (
                  <div className="my-4 overflow-x-auto rounded-xl border border-border bg-white">
                    <table className="w-full border-collapse text-left text-[13px]">
                      <thead>
                        <tr className="border-b border-border bg-secondary/90">
                          {sec.table.headers.map((h) => (
                            <th
                              key={h}
                              className={cn(
                                "whitespace-nowrap px-3 py-2.5 text-[12px] font-semibold text-foreground",
                                isStatusHeader(h) && "text-center",
                              )}
                            >
                              {h}
                            </th>
                          ))}
                        </tr>
                      </thead>
                      <tbody>
                        {sec.table.rows.map((row, rIdx) => (
                          <tr
                            key={rIdx}
                            className="border-b border-border transition-colors last:border-b-0 hover:bg-secondary/35"
                          >
                            {row.map((cell, cIdx) => {
                              const header = sec.table?.headers[cIdx] ?? "";
                              if (isStatusHeader(header)) {
                                return (
                                  <td key={cIdx} className="whitespace-nowrap px-2.5 py-2.5 text-center align-top">
                                    {renderStatusBadge(cell)}
                                  </td>
                                );
                              }
                              if (isCodeListHeader(header)) {
                                return (
                                  <td key={cIdx} className="w-[126px] max-w-[144px] px-3 py-2.5 align-top">
                                    {renderCodeTokens(cell)}
                                  </td>
                                );
                              }
                              return (
                                <td
                                  key={cIdx}
                                  className={cn(
                                    "px-3 py-2.5 align-top leading-6",
                                    cIdx === 0
                                      ? "whitespace-nowrap font-semibold text-foreground"
                                      : isWideDescriptionHeader(header)
                                        ? "break-words [overflow-wrap:anywhere] text-slate-600"
                                        : "break-words text-slate-600",
                                  )}
                                >
                                  {renderInlineCode(cell)}
                                </td>
                              );
                            })}
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}

                {sec.codeTabs && sec.codeTabs.length > 0 && (
                  <CodeCard tabs={sec.codeTabs} lang={lang} className="mt-4" />
                )}
              </section>
            ))}

            {/* Prev / Next Doc Footer Navigation */}
            {(prevPage || nextPage) && (
              <nav
                aria-label="Document pagination"
                className="mt-12 grid grid-cols-1 gap-3 border-t border-border pt-6 sm:grid-cols-2"
              >
                {prevPage ? (
                  <button
                    type="button"
                    onClick={() => onSelectDoc(prevPage.slug)}
                    className="group flex cursor-pointer flex-col items-start rounded-xl border border-border bg-white p-4 text-left transition-colors hover:border-primary/40 hover:bg-accent/35"
                  >
                    <span className="inline-flex items-center gap-1 text-[11px] font-medium text-slate-400">
                      <ArrowLeft className="size-3 transition-transform group-hover:-translate-x-0.5" />
                      {lang === "zh" ? "上一篇" : "Previous"}
                    </span>
                    <span className="mt-1 text-[13.5px] font-semibold text-foreground group-hover:text-primary">
                      {prevPage.shortTitle}
                    </span>
                  </button>
                ) : (
                  <div className="hidden sm:block" />
                )}
                {nextPage && (
                  <button
                    type="button"
                    onClick={() => onSelectDoc(nextPage.slug)}
                    className="group flex cursor-pointer flex-col items-end rounded-xl border border-border bg-white p-4 text-right transition-colors hover:border-primary/40 hover:bg-accent/35"
                  >
                    <span className="inline-flex items-center gap-1 text-[11px] font-medium text-slate-400">
                      {lang === "zh" ? "下一篇" : "Next"}
                      <ArrowRight className="size-3 transition-transform group-hover:translate-x-0.5" />
                    </span>
                    <span className="mt-1 text-[13.5px] font-semibold text-foreground group-hover:text-primary">
                      {nextPage.shortTitle}
                    </span>
                  </button>
                )}
              </nav>
            )}
          </article>

          {/* Right Sticky TOC */}
          <aside className="hidden min-w-0 lg:sticky lg:top-[82px] lg:block lg:self-start">
            <div className="mb-2.5 text-[11px] font-bold tracking-wider uppercase text-slate-400">
              {copy.tocTitle}
            </div>
            <ul className="m-0 list-none border-l border-border p-0">
              {page.sections.map((s) => {
                const isActive = activeSectionId === s.id;
                return (
                  <li key={s.id}>
                    <a
                      href={`#doc-${s.id}`}
                      onClick={(e) => {
                        e.preventDefault();
                        setActiveSectionId(s.id);
                        document.getElementById(`doc-${s.id}`)?.scrollIntoView({
                          behavior: "smooth",
                          block: "start",
                        });
                      }}
                      className={cn(
                        "-ml-px block border-l-2 py-1.5 pl-3 text-[12.5px] leading-snug transition-colors",
                        isActive
                          ? "border-primary font-semibold text-primary"
                          : "border-transparent text-slate-500 hover:border-slate-300 hover:text-foreground",
                      )}
                    >
                      {s.title.replace(/`/g, "")}
                    </a>
                  </li>
                );
              })}
            </ul>

            <Card className="mt-6 bg-[#fafbfd] p-3.5 shadow-none">
              <strong className="block text-xs font-semibold text-foreground">{copy.tocCardTitle}</strong>
              <p className="mt-1.5 mb-3 text-xs leading-relaxed text-slate-500">{copy.tocCardBody}</p>
              <Button variant="default" size="sm" className="w-full" onClick={onOpenPlayground}>
                <span>{copy.tocCardBtn}</span>
                <ArrowRight />
              </Button>
            </Card>
          </aside>
        </div>
      </div>
    </section>
  );
}
