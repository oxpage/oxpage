import { useCallback, useEffect, useRef, useState } from "react";
import { createOxPage, type OxPage, type OxPageHandle } from "oxpage";
import { DocsView } from "@/components/DocsView";
import { EnterpriseView } from "@/components/EnterpriseView";
import { FontGuideDialog } from "@/components/FontGuideDialog";
import { Navbar, type AppView } from "@/components/Navbar";
import { PlaygroundView } from "@/components/PlaygroundView";
import { ShowcaseView } from "@/components/ShowcaseView";
import { TooltipProvider } from "@/components/ui/tooltip";
import {
  SHOWCASE_CATALOG,
  getPrimarySampleIdForKind,
  type SampleKind,
} from "@/data/catalog";
import { UI_COPY, detectInitialLang, type Lang } from "@/data/i18n";
import { assetUrl, buildLocalizedUrl, syncDocumentSeo } from "@/lib/assets";
import {
  isLocalFontAccessGranted,
  supportsLocalFontAccess,
  syncLocalOfficeFonts,
} from "@/lib/localFonts";

function downloadBlob(bytes: Uint8Array, filename: string, mime: string) {
  const blob = new Blob([bytes as unknown as BlobPart], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

function parseHash(): { view: AppView; docSlug: string } {
  const hash = window.location.hash.replace(/^#/, "");
  if (hash.startsWith("docs/")) return { view: "docs", docSlug: hash.slice(5) || "quick-start" };
  if (hash === "docs") return { view: "docs", docSlug: "quick-start" };
  if (hash === "showcase") return { view: "showcase", docSlug: "quick-start" };
  if (hash === "enterprise" || hash === "offline") return { view: "enterprise", docSlug: "quick-start" };
  return { view: "playground", docSlug: "quick-start" };
}

export function App() {
  const initialRoute = parseHash();
  const [lang, setLang] = useState<Lang>(detectInitialLang);
  const [activeView, setActiveView] = useState<AppView>(initialRoute.view);
  const [docSlug, setDocSlug] = useState<string>(initialRoute.docSlug);
  const [playgroundTab, setPlaygroundTab] = useState<"preview" | "code">("preview");

  const engineRef = useRef<OxPage | null>(null);
  const docRef = useRef<OxPageHandle | null>(null);
  const fontPreloadPromiseRef = useRef<Promise<void> | null>(null);
  const lastOpenedRef = useRef<{ filename: string; bytes: Uint8Array; sampleId: string; page: number; fontCount: number } | null>(null);
  const dragDepthRef = useRef(0);

  const [engineReady, setEngineReady] = useState(false);
  const [activeSampleId, setActiveSampleId] = useState<string>(() => getPrimarySampleIdForKind("pptx", lang));
  const [activeFilename, setActiveFilename] = useState<string>("");
  const [docKind, setDocKind] = useState<string>("pptx");
  const [pageCount, setPageCount] = useState<number>(0);
  const [currentPage, setCurrentPage] = useState<number>(0);
  const [sheetNames, setSheetNames] = useState<readonly string[]>([]);
  const [currentSheet, setCurrentSheet] = useState<number>(0);
  const [sheetMode, setSheetMode] = useState<"print" | "viewport">("print");
  const [zoom, setZoom] = useState<number>(1.0);
  const [svgHtml, setSvgHtml] = useState<string>("");
  const [thumbnails, setThumbnails] = useState<Record<number, string>>({});
  const thumbnailsRef = useRef<Record<number, string>>({});
  thumbnailsRef.current = thumbnails;
  const [loadingMessage, setLoadingMessage] = useState<string | null>(() => UI_COPY[lang].initLoading);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [timing, setTiming] = useState<{ openMs: string | null; renderMs: string } | null>(null);
  const [fontFaceCount, setFontFaceCount] = useState<number>(0);
  const [systemFontState, setSystemFontState] = useState<"idle" | "syncing" | "synced" | "denied" | "empty">("idle");
  const [fontActionFeedback, setFontActionFeedback] = useState<boolean>(false);
  const [customFontsUploaded, setCustomFontsUploaded] = useState<boolean>(false);
  const [syncedFontSummary, setSyncedFontSummary] = useState<{ count: number; families: string[] } | null>(null);
  const [fontBannerDismissed, setFontBannerDismissed] = useState<boolean>(false);
  const [showFontGuideModal, setShowFontGuideModal] = useState<boolean>(false);
  const [coachmarkDismissed, setCoachmarkDismissed] = useState<boolean>(false);
  const canSyncSystemFonts = supportsLocalFontAccess();
  const manualFontTriggerRef = useRef<(() => void) | null>(null);
  const openLocalFileRef = useRef<((file: File) => Promise<void>) | null>(null);
  const [isFullscreen, setIsFullscreen] = useState<boolean>(false);
  const [isDragging, setIsDragging] = useState<boolean>(false);

  const c = UI_COPY[lang];

  const navigate = useCallback((nextView: AppView, nextSlug?: string) => {
    setActiveView(nextView);
    const resolvedSlug = nextSlug ?? "quick-start";
    if (nextSlug) setDocSlug(resolvedSlug);
    const targetHash = nextView === "docs" ? `#docs/${resolvedSlug}` : `#${nextView}`;
    if (window.location.hash !== targetHash) {
      history.replaceState(null, "", targetHash);
    }
    window.scrollTo({ top: 0, behavior: "instant" });
  }, []);

  const renderPageFromDoc = useCallback(
    (
      doc: OxPageHandle,
      pageIdx: number,
      sheetIdx: number,
      mode: "print" | "viewport",
      openMs: string | null = null,
    ) => {
      const t0 = performance.now();
      const svg =
        doc.kind === "xlsx" && mode === "viewport"
          ? doc.renderSheetViewportSvg(sheetIdx, {
              scrollX: 0,
              scrollY: 0,
              widthPt: 920,
              heightPt: 520,
            })
          : doc.renderPageSvg(pageIdx);
      const renderMs = (performance.now() - t0).toFixed(1);
      setSvgHtml(svg);
      setTiming({ openMs, renderMs });
    },
    [],
  );

  const openBytes = useCallback(
    async (filename: string, bytes: Uint8Array, sampleId = "", initialPage = 0) => {
      const engine = engineRef.current;
      if (!engine) return;
      setLoadingMessage(UI_COPY[lang].parsing(filename));
      setErrorMessage(null);
      try {
        if (docRef.current) {
          docRef.current.dispose();
          docRef.current = null;
        }
        const t0 = performance.now();
        const doc = await engine.open(filename, bytes);
        const openMs = (performance.now() - t0).toFixed(1);
        docRef.current = doc;

        const targetPage = Math.min(Math.max(0, initialPage), Math.max(0, doc.pageCount - 1));
        lastOpenedRef.current = {
          filename,
          bytes,
          sampleId,
          page: targetPage,
          fontCount: engine.fontFaceCount,
        };
        setActiveFilename(filename);
        setActiveSampleId(sampleId);
        setDocKind(doc.kind);
        setPageCount(doc.pageCount);
        setSheetNames(doc.sheetNames);
        setCurrentPage(targetPage);
        setCurrentSheet(0);
        setSheetMode("print");
        setZoom(1.0);

        const initialThumbs: Record<number, string> = {};
        if (doc.pageCount > 1) {
          const preloadEnd = Math.min(doc.pageCount, 12);
          for (let i = 0; i < preloadEnd; i++) {
            initialThumbs[i] = doc.renderPageSvg(i);
          }
          if (targetPage >= preloadEnd && targetPage < doc.pageCount) {
            initialThumbs[targetPage] = doc.renderPageSvg(targetPage);
          }
        }
        thumbnailsRef.current = initialThumbs;
        setThumbnails(initialThumbs);
        renderPageFromDoc(doc, targetPage, 0, "print", openMs);
        setLoadingMessage(null);
      } catch (err) {
        setLoadingMessage(null);
        setErrorMessage(UI_COPY[lang].parseFailed(filename, err instanceof Error ? err.message : String(err)));
      }
    },
    [lang, renderPageFromDoc],
  );

  const openBytesRef = useRef<typeof openBytes | null>(null);
  openBytesRef.current = openBytes;

  const loadCatalogSample = useCallback(
    async (sampleId: string) => {
      const entry = SHOWCASE_CATALOG.find((item) => item.id === sampleId) ?? SHOWCASE_CATALOG[0];
      const res = await fetch(assetUrl(`samples/${entry.file}`));
      if (!res.ok) return;
      const bytes = new Uint8Array(await res.arrayBuffer());
      await openBytes(entry.file, bytes, entry.id, entry.initialPage);
    },
    [openBytes],
  );

  // Sync <html lang>, <title>, <meta description>, OG tags, and canonical URL for EN / zh-CN SEO
  useEffect(() => {
    const copy = UI_COPY[lang];
    const title =
      activeView === "showcase"
        ? copy.showcaseTitle
        : activeView === "docs"
          ? copy.docsTitle
          : activeView === "enterprise"
            ? copy.enterpriseTitle
            : copy.pageTitle;
    syncDocumentSeo({
      lang,
      title,
      description: copy.pageDescription,
      hash: window.location.hash,
    });
  }, [lang, activeView, docSlug]);

  // Boot WASM engine once + preload bundled open-source Latin + CJK fonts for crisp PDF & PNG export
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const instance = await createOxPage();
        if (cancelled) {
          instance.dispose();
          return;
        }
        engineRef.current = instance;
        setFontFaceCount(instance.fontFaceCount);
        setEngineReady(true);

        const loadFontSpecs = async (
          specs: Array<{ url: string; cssFamily?: string; cssWeight?: string }>,
        ): Promise<number> => {
          const fetched = await Promise.all(
            specs.map(async ({ url, cssFamily, cssWeight }) => {
              try {
                const res = await fetch(url);
                if (!res.ok) return null;
                const buf = new Uint8Array(await res.arrayBuffer());
                if (cssFamily && typeof FontFace !== "undefined" && "fonts" in document) {
                  try {
                    const face = new FontFace(
                      cssFamily,
                      buf.slice().buffer,
                      cssWeight ? { weight: cssWeight } : undefined,
                    );
                    await face.load();
                    document.fonts.add(face);
                  } catch {
                    // ignore restricted CSS font registration
                  }
                }
                return buf;
              } catch {
                return null;
              }
            }),
          );
          if (cancelled || engineRef.current !== instance) return instance.fontFaceCount;
          let total = instance.fontFaceCount;
          for (const buf of fetched) {
            if (buf) total = await instance.loadFont(buf);
          }
          return total;
        };

        // Stage 1: Core Office metric-compatible Latin + Math + CJK fallback (12 faces)
        const stage1 = (async () => {
          const coreTotal = await loadFontSpecs([
            { url: assetUrl("oxpage-assets/fonts/Carlito-Regular.ttf"), cssFamily: "Carlito", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/Carlito-Bold.ttf"), cssFamily: "Carlito", cssWeight: "700" },
            { url: assetUrl("oxpage-assets/fonts/Caladea-Regular.ttf"), cssFamily: "Caladea", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/Caladea-Bold.ttf"), cssFamily: "Caladea", cssWeight: "700" },
            { url: assetUrl("oxpage-assets/fonts/LiberationSans-Regular.ttf"), cssFamily: "Liberation Sans", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/LiberationSans-Bold.ttf"), cssFamily: "Liberation Sans", cssWeight: "700" },
            { url: assetUrl("oxpage-assets/fonts/LiberationSerif-Regular.ttf"), cssFamily: "Liberation Serif", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/LiberationSerif-Bold.ttf"), cssFamily: "Liberation Serif", cssWeight: "700" },
            { url: assetUrl("oxpage-assets/fonts/LiberationMono-Regular.ttf"), cssFamily: "Liberation Mono", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/STIXTwoMath-Regular.ttf"), cssFamily: "STIX Two Math", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/DejaVuSans.ttf"), cssFamily: "OxPage Sans", cssWeight: "400" },
            { url: assetUrl("oxpage-assets/fonts/DroidSansFallbackFull.ttf"), cssFamily: "OxPage CJK", cssWeight: "400" },
          ]);
          if (cancelled || engineRef.current !== instance) return;
          setFontFaceCount(coreTotal);
          const prevCore = lastOpenedRef.current;
          if (prevCore && prevCore.fontCount < coreTotal) {
            void openBytesRef.current?.(prevCore.filename, prevCore.bytes, prevCore.sampleId, prevCore.page);
          }

          // Stage 2: Proportional Japanese & CJK Serif enhancement (IPAPGothic + IPAPMincho)
          // + Automatic silent OS font sync for returning Chrome/Edge visitors who already granted permission
          void (async () => {
            const enhancedTotal = await loadFontSpecs([
              { url: assetUrl("oxpage-assets/fonts/ipagp.ttf"), cssFamily: "IPAPGothic", cssWeight: "400" },
              { url: assetUrl("oxpage-assets/fonts/ipamp.ttf"), cssFamily: "IPAPMincho", cssWeight: "400" },
            ]);
            if (cancelled || engineRef.current !== instance) return;
            setFontFaceCount(enhancedTotal);
            const prevEnh = lastOpenedRef.current;
            if (prevEnh && prevEnh.fontCount < enhancedTotal) {
              void openBytesRef.current?.(prevEnh.filename, prevEnh.bytes, prevEnh.sampleId, prevEnh.page);
            }

            if (await isLocalFontAccessGranted()) {
              if (cancelled || engineRef.current !== instance) return;
              setSystemFontState("syncing");
              const res = await syncLocalOfficeFonts((bytes) => instance.loadFont(bytes));
              if (cancelled || engineRef.current !== instance) return;
              const sysTotal = instance.fontFaceCount;
              setFontFaceCount(sysTotal);
              if (!res.denied && res.loadedBlobs > 0) {
                setSystemFontState("synced");
                setSyncedFontSummary({ count: res.matchedFamilies, families: res.familySample });
                const prevSys = lastOpenedRef.current;
                if (prevSys && prevSys.fontCount < sysTotal) {
                  void openBytesRef.current?.(prevSys.filename, prevSys.bytes, prevSys.sampleId, prevSys.page);
                }
              } else {
                setSystemFontState("idle");
              }
            }
          })();
        })();
        fontPreloadPromiseRef.current = stage1;
      } catch (err) {
        if (!cancelled) {
          setLoadingMessage(null);
          setErrorMessage(err instanceof Error ? err.message : String(err));
        }
      }
    })();
    return () => {
      cancelled = true;
      docRef.current?.dispose();
      docRef.current = null;
      engineRef.current?.dispose();
      engineRef.current = null;
    };
  }, []);

  const ensureFontsAndRelayoutIfNeeded = useCallback(async () => {
    if (fontPreloadPromiseRef.current) {
      await fontPreloadPromiseRef.current;
    }
    const engine = engineRef.current;
    const prev = lastOpenedRef.current;
    if (engine && prev && prev.fontCount === 0 && engine.fontFaceCount > 0) {
      await openBytes(prev.filename, prev.bytes, prev.sampleId, currentPage);
    }
  }, [currentPage, openBytes]);

  // Load initial sample once WASM engine is ready
  const initialLoadedRef = useRef(false);
  useEffect(() => {
    if (engineReady && !initialLoadedRef.current) {
      initialLoadedRef.current = true;
      void loadCatalogSample(getPrimarySampleIdForKind("pptx", lang));
    }
  }, [engineReady, lang, loadCatalogSample]);

  // Hash navigation listener
  useEffect(() => {
    const onHash = () => {
      const next = parseHash();
      setActiveView(next.view);
      if (next.view === "docs") setDocSlug(next.docSlug);
    };
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  // Keyboard navigation + fullscreen + global drag-and-drop
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (activeView !== "playground" || playgroundTab !== "preview" || !docRef.current) return;
      if (docRef.current.kind === "xlsx" && sheetMode === "viewport") return;
      if (e.key === "ArrowRight" && currentPage + 1 < docRef.current.pageCount) {
        const next = currentPage + 1;
        setCurrentPage(next);
        renderPageFromDoc(docRef.current, next, currentSheet, sheetMode);
      } else if (e.key === "ArrowLeft" && currentPage > 0) {
        const prev = currentPage - 1;
        setCurrentPage(prev);
        renderPageFromDoc(docRef.current, prev, currentSheet, sheetMode);
      }
    };
    const onFs = () => setIsFullscreen(Boolean(document.fullscreenElement));
    const onDragEnter = (e: DragEvent) => {
      e.preventDefault();
      dragDepthRef.current += 1;
      setIsDragging(true);
    };
    const onDragOver = (e: DragEvent) => e.preventDefault();
    const onDragLeave = () => {
      dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
      if (dragDepthRef.current === 0) setIsDragging(false);
    };
    const onDrop = async (e: DragEvent) => {
      e.preventDefault();
      dragDepthRef.current = 0;
      setIsDragging(false);
      const file = e.dataTransfer?.files?.[0];
      if (!file) return;
      await openLocalFileRef.current?.(file);
    };

    window.addEventListener("keydown", onKeyDown);
    document.addEventListener("fullscreenchange", onFs);
    window.addEventListener("dragenter", onDragEnter);
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("dragleave", onDragLeave);
    window.addEventListener("drop", onDrop);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      document.removeEventListener("fullscreenchange", onFs);
      window.removeEventListener("dragenter", onDragEnter);
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("dragleave", onDragLeave);
      window.removeEventListener("drop", onDrop);
    };
  }, [activeView, playgroundTab, currentPage, currentSheet, sheetMode, navigate, openBytes, renderPageFromDoc]);

  const handleLanguageChange = (nextLang: Lang) => {
    if (nextLang === lang) return;
    setLang(nextLang);
    try {
      localStorage.setItem("oxpage_lang", nextLang);
    } catch {
      // ignore restricted storage
    }
    const targetHash = activeView === "docs" ? `#docs/${docSlug}` : `#${activeView}`;
    try {
      history.replaceState(null, "", buildLocalizedUrl(nextLang, targetHash));
    } catch {
      // ignore history errors on file:// origins
    }
    const currentEntry = SHOWCASE_CATALOG.find((item) => item.id === activeSampleId);
    if (currentEntry && currentEntry.kind !== "csv") {
      const pairedId =
        currentEntry.initialPage === 2
          ? `pptx-chart-${nextLang}`
          : getPrimarySampleIdForKind(currentEntry.kind, nextLang);
      void loadCatalogSample(pairedId);
    }
  };

  const handleRequestThumbnail = useCallback((pageIdx: number) => {
    const doc = docRef.current;
    if (!doc || pageIdx < 0 || pageIdx >= doc.pageCount) return;
    if (thumbnailsRef.current[pageIdx] !== undefined) return;
    const svg = doc.renderPageSvg(pageIdx);
    setThumbnails((prev) => {
      if (prev[pageIdx] !== undefined) return prev;
      const next = { ...prev, [pageIdx]: svg };
      thumbnailsRef.current = next;
      return next;
    });
  }, []);

  const handleSelectPage = (idx: number) => {
    if (!docRef.current) return;
    setCurrentPage(idx);
    handleRequestThumbnail(idx);
    renderPageFromDoc(docRef.current, idx, currentSheet, sheetMode);
  };

  const handleSelectSheet = (idx: number) => {
    if (!docRef.current) return;
    setCurrentSheet(idx);
    setSheetMode("viewport");
    renderPageFromDoc(docRef.current, currentPage, idx, "viewport");
  };

  const handleChangeSheetMode = (mode: "print" | "viewport") => {
    if (!docRef.current) return;
    setSheetMode(mode);
    renderPageFromDoc(docRef.current, currentPage, currentSheet, mode);
  };

  const handleOpenLocalFile = async (file: File) => {
    navigate("playground");
    setPlaygroundTab("preview");
    setFontBannerDismissed(false);
    await openBytes(file.name, new Uint8Array(await file.arrayBuffer()), "");
    if (systemFontState !== "synced" && !customFontsUploaded) {
      setShowFontGuideModal(true);
    }
  };
  openLocalFileRef.current = handleOpenLocalFile;

  const handleLoadFonts = async (files: FileList) => {
    if (!engineRef.current) return;
    let total = engineRef.current.fontFaceCount;
    for (const f of Array.from(files)) {
      total = await engineRef.current.loadFont(f);
    }
    setFontFaceCount(total);
    setCustomFontsUploaded(true);
    setShowFontGuideModal(false);
    const prev = lastOpenedRef.current;
    if (prev && total > 0) {
      await openBytes(prev.filename, prev.bytes, prev.sampleId, currentPage);
    }
  };

  const handleDismissCoachmark = () => {
    setCoachmarkDismissed(true);
  };

  const handleSyncSystemFonts = async () => {
    const engine = engineRef.current;
    if (!engine || systemFontState === "syncing") return;
    setSystemFontState("syncing");
    setFontActionFeedback(true);
    setFontBannerDismissed(false);
    handleDismissCoachmark();
    try {
      const res = await syncLocalOfficeFonts((bytes) => engine.loadFont(bytes));
      const total = engine.fontFaceCount;
      setFontFaceCount(total);
      if (res.denied) {
        setSystemFontState("denied");
        return;
      }
      if (res.loadedBlobs === 0) {
        setSystemFontState("empty");
        return;
      }
      setSystemFontState("synced");
      setSyncedFontSummary({ count: res.matchedFamilies, families: res.familySample });
      setShowFontGuideModal(false);
      const prev = lastOpenedRef.current;
      if (prev) {
        await openBytes(prev.filename, prev.bytes, prev.sampleId, currentPage);
      }
    } catch {
      setSystemFontState("idle");
    }
  };

  const handleExportPng = async () => {
    if (!docRef.current) return;
    await ensureFontsAndRelayoutIfNeeded();
    if (!docRef.current) return;
    downloadBlob(
      docRef.current.renderPagePng(currentPage, 150),
      `${activeFilename}.page-${currentPage + 1}.png`,
      "image/png",
    );
  };

  const handleExportPdf = async () => {
    if (!docRef.current) return;
    await ensureFontsAndRelayoutIfNeeded();
    if (!docRef.current) return;
    downloadBlob(docRef.current.exportPdf(), `${activeFilename}.pdf`, "application/pdf");
  };

  const handleToggleFullscreen = (el: HTMLElement | null) => {
    if (!el) return;
    if (document.fullscreenElement) void document.exitFullscreen();
    else void el.requestFullscreen?.();
  };

  return (
    <TooltipProvider delayDuration={250}>
      <div className="flex min-h-screen w-full max-w-full flex-col overflow-x-clip bg-white text-foreground">
        <Navbar
          activeView={activeView}
          lang={lang}
          onSelectView={(v) => navigate(v, v === "docs" ? docSlug : undefined)}
          onChangeLang={handleLanguageChange}
        />

        <main className="flex-1">
          {activeView === "playground" && (
            <PlaygroundView
              lang={lang}
              activeTab={playgroundTab}
              onChangeTab={setPlaygroundTab}
              activeSampleId={activeSampleId}
              activeFilename={activeFilename}
              docKind={docKind}
              pageCount={pageCount}
              currentPage={currentPage}
              onSelectPage={handleSelectPage}
              sheetNames={sheetNames}
              currentSheet={currentSheet}
              onSelectSheet={handleSelectSheet}
              sheetMode={sheetMode}
              onChangeSheetMode={handleChangeSheetMode}
              zoom={zoom}
              onZoomChange={setZoom}
              svgHtml={svgHtml}
              thumbnails={thumbnails}
              onRequestThumbnail={handleRequestThumbnail}
              loadingMessage={loadingMessage}
              errorMessage={errorMessage}
              timing={timing}
              fontFaceCount={fontFaceCount}
              canSyncSystemFonts={canSyncSystemFonts}
              systemFontState={systemFontState}
              fontActionFeedback={fontActionFeedback}
              syncedFontSummary={syncedFontSummary}
              fontBannerDismissed={fontBannerDismissed}
              onDismissFontBanner={() => setFontBannerDismissed(true)}
              showCoachmark={
                canSyncSystemFonts &&
                systemFontState !== "synced" &&
                !customFontsUploaded &&
                !coachmarkDismissed &&
                !showFontGuideModal &&
                engineReady
              }
              onDismissCoachmark={handleDismissCoachmark}
              onRegisterFontPicker={(fn) => {
                manualFontTriggerRef.current = fn;
              }}
              onSyncSystemFonts={() => void handleSyncSystemFonts()}
              isFullscreen={isFullscreen}
              onToggleFullscreen={handleToggleFullscreen}
              onSelectFormat={(kind: SampleKind) => void loadCatalogSample(getPrimarySampleIdForKind(kind, lang))}
              onOpenLocalFile={(f) => void handleOpenLocalFile(f)}
              onLoadFonts={(fs) => void handleLoadFonts(fs)}
              onExportPng={() => void handleExportPng()}
              onExportPdf={() => void handleExportPdf()}
              onGoShowcase={() => navigate("showcase")}
              onGoFormatsDoc={() => navigate("docs", "formats")}
              onGoFrameworksDoc={() => navigate("docs", "frameworks")}
              onGoEnterprise={() => navigate("enterprise")}
            />
          )}

          {activeView === "showcase" && (
            <ShowcaseView
              lang={lang}
              onOpenSample={(id) => {
                navigate("playground");
                setPlaygroundTab("preview");
                void loadCatalogSample(id);
              }}
            />
          )}

          {activeView === "docs" && (
            <DocsView
              lang={lang}
              slug={docSlug}
              onSelectDoc={(slug) => navigate("docs", slug)}
              onOpenPlayground={() => navigate("playground")}
            />
          )}

          {activeView === "enterprise" && (
            <EnterpriseView
              lang={lang}
              onOpenPlayground={() => navigate("playground")}
            />
          )}
        </main>

        {/* Minimal Univer-style Footer */}
        <footer className="mt-10 border-t border-border bg-[#fafbfd] py-6 text-[12.5px] text-slate-500 sm:mt-12">
          <div className="mx-auto flex max-w-[1280px] flex-wrap items-center justify-between gap-3 px-4 sm:px-6">
            <div>
              © 2026 <strong className="text-foreground">oxpage</strong> · {c.footerCopy}
            </div>
            <div className="flex flex-wrap items-center gap-x-4 gap-y-2 sm:gap-5">
              <button type="button" onClick={() => navigate("playground")} className="cursor-pointer hover:text-foreground">
                {c.playground}
              </button>
              <button type="button" onClick={() => navigate("showcase")} className="cursor-pointer hover:text-foreground">
                {c.showcase}
              </button>
              <button type="button" onClick={() => navigate("docs", "quick-start")} className="cursor-pointer hover:text-foreground">
                {c.docs}
              </button>
              <button type="button" onClick={() => navigate("enterprise")} className="cursor-pointer hover:text-foreground">
                {c.enterprise}
              </button>
              <a
                href="https://github.com/oxpage/oxpage"
                target="_blank"
                rel="noreferrer"
                className="hover:text-foreground"
              >
                GitHub ↗
              </a>
            </div>
          </div>
        </footer>

        {/* Full-screen Drag Overlay */}
        {isDragging && (
          <div className="pointer-events-none fixed inset-0 z-50 grid place-items-center bg-[#f4f7ff]/88 backdrop-blur-sm">
            <div className="rounded-2xl border-2 border-dashed border-primary bg-white px-14 py-10 text-center shadow-2xl shadow-primary/15">
              <h3 className="text-lg font-bold text-foreground">{c.dropTitle}</h3>
              <p className="mt-2 text-sm text-slate-500">{c.dropSub}</p>
            </div>
          </div>
        )}

        <FontGuideDialog
          open={showFontGuideModal}
          lang={lang}
          filename={activeFilename}
          canSyncSystemFonts={canSyncSystemFonts}
          systemFontState={systemFontState}
          onSyncSystemFonts={() => void handleSyncSystemFonts()}
          onManualUpload={() => manualFontTriggerRef.current?.()}
          onClose={() => setShowFontGuideModal(false)}
        />
      </div>
    </TooltipProvider>
  );
}

export default App;
