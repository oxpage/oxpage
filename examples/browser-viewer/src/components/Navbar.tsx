import { useEffect, useState } from "react";
import { Star } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

const GITHUB_STAR_CACHE_KEY = "oxpage:github-stars:v1";
const GITHUB_STAR_TTL_MS = 30 * 60 * 1000;

function formatStarCount(count: number): string {
  if (count >= 1000) {
    return `${(count / 1000).toFixed(count >= 10000 ? 0 : 1)}k`;
  }
  return String(count);
}

function readCachedStars(): { count: number; fresh: boolean } | null {
  try {
    const raw = window.localStorage.getItem(GITHUB_STAR_CACHE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as { count?: unknown; ts?: unknown };
    if (typeof parsed.count !== "number" || typeof parsed.ts !== "number") return null;
    return {
      count: parsed.count,
      fresh: Date.now() - parsed.ts < GITHUB_STAR_TTL_MS,
    };
  } catch {
    return null;
  }
}

function useGitHubStarCount(): number | null {
  const [stars, setStars] = useState<number | null>(() => {
    if (typeof window === "undefined") return null;
    return readCachedStars()?.count ?? null;
  });

  useEffect(() => {
    const cached = readCachedStars();
    if (cached?.fresh) return;

    const controller = new AbortController();
    fetch("https://api.github.com/repos/oxpage/oxpage", {
      signal: controller.signal,
      headers: { Accept: "application/vnd.github+json" },
    })
      .then((res) => (res.ok ? res.json() : null))
      .then((data: { stargazers_count?: unknown } | null) => {
        if (data && typeof data.stargazers_count === "number") {
          setStars(data.stargazers_count);
          try {
            window.localStorage.setItem(
              GITHUB_STAR_CACHE_KEY,
              JSON.stringify({ count: data.stargazers_count, ts: Date.now() }),
            );
          } catch {
            // ignore storage quota / private-mode errors
          }
        }
      })
      .catch(() => {
        // silently fall back to cached count or icon-only state
      });

    return () => controller.abort();
  }, []);

  return stars;
}

export type AppView = "playground" | "showcase" | "docs" | "enterprise";

interface NavbarProps {
  activeView: AppView;
  lang: Lang;
  onSelectView: (view: AppView) => void;
  onChangeLang: (lang: Lang) => void;
}

export function Navbar({ activeView, lang, onSelectView, onChangeLang }: NavbarProps) {
  const c = UI_COPY[lang];
  const starCount = useGitHubStarCount();
  const navItems: { id: AppView; label: string }[] = [
    { id: "playground", label: c.playground },
    { id: "showcase", label: c.showcase },
    { id: "docs", label: c.docs },
    { id: "enterprise", label: c.enterprise },
  ];

  return (
    <header className="sticky top-0 z-40 border-b border-border bg-white/92 backdrop-blur-md">
      <div className="mx-auto flex h-[54px] max-w-[1280px] items-center justify-between gap-2 px-4 sm:px-6 md:h-[58px] md:gap-4">
        <button
          type="button"
          onClick={() => onSelectView("playground")}
          className="inline-flex shrink-0 cursor-pointer items-center gap-2 text-left sm:gap-2.5"
        >
          <svg width="26" height="26" viewBox="0 0 128 128" fill="none" aria-hidden="true" className="sm:size-7">
            <defs>
              <linearGradient id="nav-ox-mid" x1="24" y1="22" x2="104" y2="106" gradientUnits="userSpaceOnUse">
                <stop offset="0%" stopColor="#3B82F6" />
                <stop offset="55%" stopColor="#274FEE" />
                <stop offset="100%" stopColor="#4F46E5" />
              </linearGradient>
            </defs>
            <rect x="6" y="6" width="116" height="116" rx="28" fill="#EEF3FF" stroke="#DBE6FF" strokeWidth="4" />
            <rect x="28" y="34" width="58" height="68" rx="15" fill="url(#nav-ox-mid)" />
            <path
              d="M52 28 H84 C92.8366 28 100 35.1634 100 44 V78 C100 86.8366 92.8366 94 84 94 H52 C43.1634 94 36 86.8366 36 78 V44 C36 35.1634 43.1634 28 52 28 Z"
              fill="#FFFFFF"
              fillOpacity="0.94"
              stroke="#3B82F6"
              strokeWidth="3"
            />
            <rect x="50" y="44" width="36" height="34" rx="10" fill="url(#nav-ox-mid)" />
            <circle cx="68" cy="61" r="8.5" fill="#FFFFFF" />
            <circle cx="68" cy="61" r="3.5" fill="#274FEE" />
          </svg>
          <span className="text-[15.5px] font-bold tracking-tight text-foreground sm:text-[16px]">oxpage</span>
          <Badge className="hidden lg:inline-flex">{c.brandTag}</Badge>
        </button>

        {/* Desktop Primary Navigation */}
        <nav className="hidden items-center gap-1 md:inline-flex" aria-label="Primary navigation">
          {navItems.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectView(item.id)}
              className={cn(
                "h-[34px] shrink-0 cursor-pointer whitespace-nowrap rounded-full px-3.5 text-[13.5px] font-medium transition-colors",
                activeView === item.id
                  ? "bg-[#eef2f8] font-semibold text-foreground"
                  : "text-slate-600 hover:bg-secondary hover:text-foreground",
              )}
            >
              {item.label}
            </button>
          ))}
        </nav>

        <div className="inline-flex shrink-0 items-center gap-1.5 sm:gap-2.5">
          <Tabs value={lang} onValueChange={(v) => onChangeLang(v as Lang)}>
            <TabsList className="h-8">
              <TabsTrigger value="zh" className="h-6.5 px-2 text-xs sm:px-2.5">
                中文
              </TabsTrigger>
              <TabsTrigger value="en" className="h-6.5 px-2 text-xs sm:px-2.5">
                EN
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="outline"
                size={starCount !== null ? "sm" : "icon"}
                className={cn(
                  "h-8 rounded-full border-border bg-white text-slate-700 shadow-none hover:bg-secondary hover:text-foreground",
                  starCount !== null ? "gap-1.5 px-2.5" : "w-8",
                )}
                asChild
              >
                <a
                  href="https://github.com/oxpage/oxpage"
                  target="_blank"
                  rel="noreferrer"
                  aria-label={
                    starCount !== null
                      ? `GitHub repository (oxpage/oxpage), ${starCount} stars`
                      : "GitHub repository (oxpage/oxpage)"
                  }
                >
                  <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className="size-4 shrink-0">
                    <path d="M12 1.27a11 11 0 0 0-3.48 21.46c.55.09.73-.28.73-.55v-1.84c-3.03.64-3.67-1.46-3.67-1.46-.55-1.29-1.28-1.65-1.28-1.65-.92-.65.1-.65.1-.65 1.1 0 1.73 1.1 1.73 1.1.92 1.65 2.57 1.2 3.21.92a2 2 0 0 1 .64-1.47c-2.47-.27-5.04-1.19-5.04-5.5 0-1.1.46-2.1 1.2-2.84a3.76 3.76 0 0 1 0-2.93s.91-.28 3.11 1.1c1.8-.49 3.7-.49 5.5 0 2.1-1.38 3.02-1.1 3.02-1.1a3.76 3.76 0 0 1 0 2.93c.83.74 1.2 1.74 1.2 2.94 0 4.21-2.57 5.13-5.04 5.4.45.37.82.92.82 2.02v3.03c0 .27.1.64.73.55A11 11 0 0 0 12 1.27" />
                  </svg>
                  {starCount !== null && (
                    <span className="inline-flex items-center gap-1 border-l border-border/90 pl-1.5 font-mono text-[11.5px] font-semibold tabular-nums text-slate-700">
                      <Star className="size-3 fill-amber-400 text-amber-500" aria-hidden="true" />
                      {formatStarCount(starCount)}
                    </span>
                  )}
                </a>
              </Button>
            </TooltipTrigger>
            <TooltipContent>
              {lang === "zh" ? "在 GitHub 点个 Star · oxpage/oxpage" : "Star on GitHub · oxpage/oxpage"}
            </TooltipContent>
          </Tooltip>
        </div>
      </div>

      {/* Mobile Secondary Navigation Bar */}
      <nav
        className="flex items-center gap-1 overflow-x-auto border-t border-border/70 px-3 py-1.5 md:hidden"
        aria-label="Mobile navigation"
      >
        {navItems.map((item) => (
          <button
            key={item.id}
            type="button"
            onClick={() => onSelectView(item.id)}
            className={cn(
              "h-8 shrink-0 flex-1 cursor-pointer whitespace-nowrap rounded-full px-3 text-center text-[12.5px] font-medium transition-colors",
              activeView === item.id
                ? "bg-[#eef2f8] font-semibold text-foreground"
                : "text-slate-600 hover:bg-secondary hover:text-foreground",
            )}
          >
            {item.label}
          </button>
        ))}
      </nav>
    </header>
  );
}
