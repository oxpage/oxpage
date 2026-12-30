import { useState } from "react";
import { Check, Copy } from "lucide-react";
import type { CodeTab } from "@/data/catalog";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

const TOK_RE =
  /(\/\/.*$|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|(?<=^|\s)#.*$|\b(?:import|from|export|default|const|let|var|type|interface|await|async|try|catch|finally|fn|for|in|if|else|return|Ok|Err|Result|mut|new|true|false|null|function|oxpage|cargo|pnpm|npm|bash)\b|\b\d+(?:\.\d+)?\b|\b[A-Za-z_]\w*(?=\s*\())/g;

function escapeHtml(str: string): string {
  return str.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function highlightCode(code: string): string {
  return code
    .split("\n")
    .map((line) => {
      let out = "";
      let last = 0;
      for (const m of line.matchAll(TOK_RE)) {
        const idx = m.index ?? 0;
        const tok = m[0];
        if (idx > last) out += escapeHtml(line.slice(last, idx));
        let cls = "";
        if (tok.startsWith("//") || tok.startsWith("#")) cls = "tok-cm";
        else if (tok.startsWith('"') || tok.startsWith("'")) cls = "tok-str";
        else if (/^\d/.test(tok)) cls = "tok-num";
        else if (
          /^(import|from|export|default|const|let|var|type|interface|await|async|try|catch|finally|fn|for|in|if|else|return|Ok|Err|Result|mut|new|true|false|null|function|oxpage|cargo|pnpm|npm|bash)$/.test(
            tok,
          )
        ) {
          cls = "tok-kw";
        } else {
          cls = "tok-fn";
        }
        out += `<span class="${cls}">${escapeHtml(tok)}</span>`;
        last = idx + tok.length;
      }
      if (last < line.length) out += escapeHtml(line.slice(last));
      return out || " ";
    })
    .join("\n");
}

interface CodeCardProps {
  tabs: CodeTab[];
  lang: Lang;
  className?: string;
  /** Full-bleed IDE workbench mode filling parent width & height (used in Playground). */
  fill?: boolean;
  /** Optional secondary action rendered next to the Copy button in the header bar. */
  headerAction?: React.ReactNode;
}

export function CodeCard({ tabs, lang, className, fill = false, headerAction }: CodeCardProps) {
  const [active, setActive] = useState(0);
  const [copied, setCopied] = useState(false);
  const copy = UI_COPY[lang];
  const current = tabs[active] ?? tabs[0];
  const lines = highlightCode(current.code).split("\n");

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(current.code);
      setCopied(true);
      setTimeout(() => setCopied(false), 1400);
    } catch {
      // ignore headless clipboard errors
    }
  };

  return (
    <div
      className={cn(
        "flex flex-col overflow-hidden bg-[#0d1117]",
        fill
          ? "h-full w-full rounded-none border-0"
          : "rounded-2xl border border-[#27303f] shadow-lg shadow-slate-950/20",
        className,
      )}
    >
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[#27303f] bg-[#161b22] px-3 py-2 sm:px-4">
        <div className="flex flex-wrap items-center gap-1">
          {tabs.map((tab, idx) => (
            <button
              key={tab.label}
              type="button"
              onClick={() => setActive(idx)}
              className={cn(
                "shrink-0 cursor-pointer whitespace-nowrap rounded-md px-2.5 py-1 text-xs font-medium transition-colors",
                idx === active ? "bg-white/14 text-white" : "text-slate-400 hover:text-slate-200",
              )}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {headerAction}
          <button
            type="button"
            onClick={() => void handleCopy()}
            className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-white/14 bg-white/5 px-2.5 py-1 text-[11.5px] font-medium text-slate-200 transition-colors hover:bg-white/12"
          >
            {copied ? <Check className="size-3 text-emerald-400" /> : <Copy className="size-3" />}
            <span>{copied ? copy.copied : copy.copy}</span>
          </button>
        </div>
      </div>

      <div className={cn("overflow-auto bg-[#0d1117]", fill ? "min-h-0 flex-1" : "")}>
        <div className="flex min-w-max py-4 font-mono text-[12.5px] leading-7">
          {fill && (
            <div
              aria-hidden="true"
              className="sticky left-0 shrink-0 select-none border-r border-white/8 bg-[#0d1117] px-3.5 text-right text-[11.5px] tabular-nums text-slate-600 sm:px-4"
            >
              {lines.map((_, idx) => (
                <div key={idx}>{idx + 1}</div>
              ))}
            </div>
          )}
          <pre className={cn("m-0 flex-1 text-slate-200", fill ? "px-4 sm:px-6" : "px-4 sm:px-5")}>
            <code>
              {lines.map((html, idx) => (
                <div key={idx} dangerouslySetInnerHTML={{ __html: html }} />
              ))}
            </code>
          </pre>
        </div>
      </div>
    </div>
  );
}
