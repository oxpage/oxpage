import { ArrowRight } from "lucide-react";
import { CodeCard } from "@/components/CodeCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { DOCS_CONTENT } from "@/data/docs";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

interface DocsViewProps {
  lang: Lang;
  slug: string;
  onSelectDoc: (slug: string) => void;
  onOpenPlayground: () => void;
}

export function DocsView({ lang, slug, onSelectDoc, onOpenPlayground }: DocsViewProps) {
  const bundle = DOCS_CONTENT[lang];
  const copy = UI_COPY[lang];
  const page = bundle.pages.find((p) => p.slug === slug) ?? bundle.pages[0];

  return (
    <section>
      <div className="mx-auto max-w-[1280px] px-4 sm:px-6">
        <div className="grid grid-cols-1 gap-6 py-5 sm:gap-10 sm:py-8 md:grid-cols-[224px_minmax(0,1fr)] lg:grid-cols-[244px_minmax(0,1fr)_216px]">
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
              <h1 className="mt-2.5 text-[24px] leading-tight font-bold tracking-tight text-foreground sm:mt-3 sm:text-[32px]">{page.title}</h1>
              <p className="mt-2 text-[14px] leading-6 text-slate-500 sm:mt-2.5 sm:text-[15px] sm:leading-7">{page.lead}</p>
            </header>

            {page.sections.map((sec) => (
              <section key={sec.id} id={`doc-${sec.id}`} className="mt-9 scroll-mt-24">
                <h2 className="text-[20px] font-semibold tracking-tight text-foreground">{sec.title}</h2>

                {sec.paragraphs?.map((para, i) => (
                  <p key={i} className="mt-2.5 text-[14.5px] leading-7 text-slate-600">
                    {para}
                  </p>
                ))}

                {sec.bullets && (
                  <ul className="mt-3 list-disc space-y-1.5 pl-5 text-[14px] leading-7 text-slate-600">
                    {sec.bullets.map((b, i) => (
                      <li key={i}>{b}</li>
                    ))}
                  </ul>
                )}

                {sec.callout && (
                  <div className="my-4 rounded-xl border border-primary/22 bg-accent px-4 py-3.5 text-[13px] leading-relaxed text-foreground">
                    <strong className="mb-1 block text-primary">{sec.callout.title}</strong>
                    <span>{sec.callout.body}</span>
                  </div>
                )}

                {sec.table && (
                  <div className="my-4 overflow-x-auto rounded-xl border border-border">
                    <table className="w-full border-collapse text-left text-[13px]">
                      <thead>
                        <tr className="border-b border-border bg-secondary">
                          {sec.table.headers.map((h) => (
                            <th key={h} className="px-3.5 py-2.5 font-semibold text-foreground">
                              {h}
                            </th>
                          ))}
                        </tr>
                      </thead>
                      <tbody>
                        {sec.table.rows.map((row, rIdx) => (
                          <tr key={rIdx} className="border-b border-border last:border-b-0">
                            {row.map((cell, cIdx) => (
                              <td
                                key={cIdx}
                                className={cn(
                                  "px-3.5 py-2.5 align-top",
                                  cIdx === 0
                                    ? "whitespace-nowrap font-mono text-xs font-semibold text-foreground"
                                    : "text-slate-600",
                                )}
                              >
                                {cell}
                              </td>
                            ))}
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
          </article>

          {/* Right Sticky TOC */}
          <aside className="hidden lg:sticky lg:top-[82px] lg:block lg:self-start">
            <div className="mb-2.5 text-[11px] font-bold tracking-wider uppercase text-slate-400">
              {copy.tocTitle}
            </div>
            <ul className="m-0 list-none border-l border-border p-0">
              {page.sections.map((s) => (
                <li key={s.id}>
                  <a
                    href={`#doc-${s.id}`}
                    onClick={(e) => {
                      e.preventDefault();
                      document.getElementById(`doc-${s.id}`)?.scrollIntoView({
                        behavior: "smooth",
                        block: "start",
                      });
                    }}
                    className="-ml-px block border-l-2 border-transparent py-1.5 pl-3 text-[12.5px] text-slate-500 transition-colors hover:border-primary hover:text-primary"
                  >
                    {s.title}
                  </a>
                </li>
              ))}
            </ul>

            <Card className="mt-6 bg-[#fafbfd] p-4 shadow-none">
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
