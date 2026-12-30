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
}

export function CodeCard({ tabs, lang, className }: CodeCardProps) {
  const [active, setActive] = useState(0);
  const [copied, setCopied] = useState(false);
  const copy = UI_COPY[lang];
  const current = tabs[active] ?? tabs[0];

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
        "overflow-hidden rounded-2xl border border-[#27303f] bg-[#0d1117] shadow-lg shadow-slate-950/20",
        className,
      )}
    >
      <div className="flex items-center justify-between gap-2 border-b border-[#27303f] bg-[#161b22] px-3.5 py-2">
        <div className="flex flex-wrap items-center gap-1">
          {tabs.map((tab, idx) => (
            <button
              key={tab.label}
              type="button"
              onClick={() => setActive(idx)}
              className={cn(
                "cursor-pointer rounded-md px-2.5 py-1 text-xs font-medium transition-colors",
                idx === active ? "bg-white/12 text-white" : "text-slate-400 hover:text-slate-200",
              )}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <button
          type="button"
          onClick={() => void handleCopy()}
          className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-white/14 bg-white/5 px-2.5 py-1 text-[11.5px] font-medium text-slate-200 transition-colors hover:bg-white/12"
        >
          {copied ? <Check className="size-3 text-emerald-400" /> : <Copy className="size-3" />}
          <span>{copied ? copy.copied : copy.copy}</span>
        </button>
      </div>
      <pre className="m-0 overflow-x-auto px-5 py-4 font-mono text-[12.5px] leading-7 text-slate-200">
        <code dangerouslySetInnerHTML={{ __html: highlightCode(current.code) }} />
      </pre>
    </div>
  );
}
