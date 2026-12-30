import { useEffect } from "react";
import { Check, Loader2, MonitorDown, ShieldCheck, Sparkles, Type, X, Zap } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { UI_COPY, type Lang } from "@/data/i18n";
import { cn } from "@/lib/utils";

export interface FontGuideDialogProps {
  open: boolean;
  lang: Lang;
  filename: string;
  canSyncSystemFonts: boolean;
  systemFontState: "idle" | "syncing" | "synced" | "denied";
  dontShowAgain: boolean;
  onToggleDontShowAgain: () => void;
  onSyncSystemFonts: () => void;
  onManualUpload: () => void;
  onClose: () => void;
}

export function FontGuideDialog({
  open,
  lang,
  filename,
  canSyncSystemFonts,
  systemFontState,
  dontShowAgain,
  onToggleDontShowAgain,
  onSyncSystemFonts,
  onManualUpload,
  onClose,
}: FontGuideDialogProps) {
  const c = UI_COPY[lang];

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && systemFontState !== "syncing") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, systemFontState, onClose]);

  if (!open) return null;

  const isSyncing = systemFontState === "syncing";

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/40 p-4 backdrop-blur-[2px]"
      role="dialog"
      aria-modal="true"
      aria-labelledby="oxpage-font-guide-title"
      onClick={(e) => {
        if (e.target === e.currentTarget && !isSyncing) onClose();
      }}
    >
      <div className="relative w-full max-w-[490px] overflow-hidden rounded-2xl border border-slate-200/90 bg-white shadow-2xl shadow-slate-950/20">
        {/* Accent top bar */}
        <div className="h-1 w-full bg-gradient-to-r from-primary via-indigo-500 to-sky-500" />

        <div className="p-6">
          <div className="flex items-start justify-between gap-3">
            <Badge variant="default" className="gap-1 px-2.5 py-0.5 text-[11px] font-semibold">
              <Sparkles className="size-3" />
              <span>{c.guideBadge}</span>
            </Badge>
            <Button
              variant="ghost"
              size="icon"
              disabled={isSyncing}
              onClick={onClose}
              aria-label={c.dismiss}
              className="-mt-1 -mr-1 size-7 text-slate-400 hover:text-slate-700"
            >
              <X className="size-4" />
            </Button>
          </div>

          <h2
            id="oxpage-font-guide-title"
            className="mt-3 text-[19px] font-bold tracking-tight text-slate-900"
          >
            {canSyncSystemFonts ? c.guideTitle : c.guideFallbackTitle}
          </h2>

          {filename && (
            <p className="mt-1.5 text-xs text-slate-500">
              {c.guideFilePrefix}{" "}
              <span className="inline-block max-w-[300px] truncate align-bottom rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[11px] font-medium text-slate-700">
                {filename}
              </span>
            </p>
          )}

          {/* 3-Point Benefit Cards */}
          <div className="mt-4 space-y-2.5 rounded-xl border border-slate-100 bg-[#fafbfd] p-3.5 text-xs">
            <div className="flex items-start gap-2.5">
              <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary">
                <Type className="size-3.5" />
              </span>
              <div className="leading-relaxed">
                <div className="font-semibold text-slate-800">{c.guidePoint1Title}</div>
                <div className="text-slate-500">{c.guidePoint1Desc}</div>
              </div>
            </div>

            <div className="flex items-start gap-2.5">
              <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-lg bg-emerald-500/10 text-emerald-600">
                <ShieldCheck className="size-3.5" />
              </span>
              <div className="leading-relaxed">
                <div className="font-semibold text-slate-800">{c.guidePoint2Title}</div>
                <div className="text-slate-500">{c.guidePoint2Desc}</div>
              </div>
            </div>

            <div className="flex items-start gap-2.5">
              <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-lg bg-amber-500/10 text-amber-600">
                <Zap className="size-3.5" />
              </span>
              <div className="leading-relaxed">
                <div className="font-semibold text-slate-800">{c.guidePoint3Title}</div>
                <div className="text-slate-500">{c.guidePoint3Desc}</div>
              </div>
            </div>
          </div>

          {systemFontState === "denied" && (
            <div className="mt-3 rounded-lg border border-amber-200 bg-amber-50/80 px-3 py-2 text-xs leading-relaxed text-amber-900">
              {c.bannerDeniedDesc}
            </div>
          )}

          {/* Primary & Secondary Actions */}
          <div className="mt-5 flex flex-col gap-2">
            {canSyncSystemFonts ? (
              <Button
                variant="default"
                disabled={isSyncing}
                onClick={onSyncSystemFonts}
                className="h-10 w-full text-[13.5px] font-semibold shadow-sm"
              >
                {isSyncing ? (
                  <Loader2 className="size-4 animate-spin" />
                ) : (
                  <MonitorDown className="size-4" />
                )}
                <span>{isSyncing ? c.guideSyncingBtn : c.guidePrimaryBtn}</span>
              </Button>
            ) : (
              <Button
                variant="default"
                onClick={() => {
                  onClose();
                  onManualUpload();
                }}
                className="h-10 w-full text-[13.5px] font-semibold shadow-sm"
              >
                <Type className="size-4" />
                <span>{c.guideManualBtn}</span>
              </Button>
            )}

            <div className="flex items-center gap-2">
              {canSyncSystemFonts && (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={isSyncing}
                  onClick={() => {
                    onClose();
                    onManualUpload();
                  }}
                  className="h-9 flex-1 text-xs"
                >
                  <Type className="size-3.5" />
                  <span>{c.guideManualBtn}</span>
                </Button>
              )}
              <Button
                variant="ghost"
                size="sm"
                disabled={isSyncing}
                onClick={onClose}
                className="h-9 flex-1 text-xs text-slate-600"
              >
                {c.guideSkipBtn}
              </Button>
            </div>
          </div>

          {/* Custom Accessible Toggle (Zero Native Checkbox) */}
          <div className="mt-4 flex items-center justify-between border-t border-slate-100 pt-3">
            <button
              type="button"
              role="checkbox"
              aria-checked={dontShowAgain}
              onClick={onToggleDontShowAgain}
              className="inline-flex cursor-pointer items-center gap-2 text-xs text-slate-500 transition-colors hover:text-slate-700"
            >
              <span
                className={cn(
                  "flex size-4 items-center justify-center rounded border transition-colors",
                  dontShowAgain
                    ? "border-primary bg-primary text-white"
                    : "border-slate-300 bg-white",
                )}
              >
                {dontShowAgain && <Check className="size-3 stroke-[3]" />}
              </span>
              <span>{c.guideDontShowAgain}</span>
            </button>
            <span className="text-[11px] text-slate-400">{c.guideReopenHint}</span>
          </div>
        </div>
      </div>
    </div>
  );
}
