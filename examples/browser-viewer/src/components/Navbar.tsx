import { ArrowUpRight } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

export type AppView = "playground" | "showcase" | "docs" | "enterprise";

interface NavbarProps {
  activeView: AppView;
  lang: Lang;
  onSelectView: (view: AppView) => void;
  onChangeLang: (lang: Lang) => void;
}

export function Navbar({ activeView, lang, onSelectView, onChangeLang }: NavbarProps) {
  const c = UI_COPY[lang];
  const navItems: { id: AppView; label: string }[] = [
    { id: "playground", label: c.playground },
    { id: "showcase", label: c.showcase },
    { id: "docs", label: c.docs },
    { id: "enterprise", label: c.enterprise },
  ];

  return (
    <header className="sticky top-0 z-40 h-[58px] border-b border-border bg-white/88 backdrop-blur-md">
      <div className="mx-auto flex h-full max-w-[1280px] items-center justify-between gap-4 px-6">
        <button
          type="button"
          onClick={() => onSelectView("playground")}
          className="inline-flex shrink-0 cursor-pointer items-center gap-2.5 text-left"
        >
          <svg width="28" height="28" viewBox="0 0 128 128" fill="none" aria-hidden="true">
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
          <span className="text-[16px] font-bold tracking-tight text-foreground">oxpage</span>
          <Badge className="hidden sm:inline-flex">{c.brandTag}</Badge>
        </button>

        <nav className="inline-flex items-center gap-1" aria-label="Primary navigation">
          {navItems.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => onSelectView(item.id)}
              className={cn(
                "h-[34px] cursor-pointer rounded-full px-3.5 text-[13.5px] font-medium transition-colors",
                activeView === item.id
                  ? "bg-[#eef2f8] font-semibold text-foreground"
                  : "text-slate-600 hover:bg-secondary hover:text-foreground",
              )}
            >
              {item.label}
            </button>
          ))}
        </nav>

        <div className="inline-flex shrink-0 items-center gap-2.5">
          <Tabs value={lang} onValueChange={(v) => onChangeLang(v as Lang)}>
            <TabsList className="h-8">
              <TabsTrigger value="en" className="h-6.5 px-2.5 text-xs">
                EN
              </TabsTrigger>
              <TabsTrigger value="zh" className="h-6.5 px-2.5 text-xs">
                中文
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <Button variant="dark" size="pill" asChild>
            <a href="https://github.com/oxpage/oxpage" target="_blank" rel="noreferrer">
              <span>GitHub</span>
              <ArrowUpRight className="size-3.5" />
            </a>
          </Button>
        </div>
      </div>
    </header>
  );
}
