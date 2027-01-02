import { useCallback, useEffect, useRef, useState } from "react";
import {
  createOxPage,
  createOxPageWorker,
  type OxPage,
  type OxPageHandle,
  type OxPageWorker,
  type OxPageWorkerHandle,
} from "oxpage";
import OxPageWorkerModule from "@/workers/oxpage.worker?worker";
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
import { fetchCachedBytes } from "@/lib/assetCache";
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

type AnyOxPage = OxPageWorker | OxPage;
type AnyOxPageHandle = OxPageWorkerHandle | OxPageHandle;

export function App() {
  const initialRoute = parseHash();
  const [lang, setLang] = useState<Lang>(detectInitialLang);
  const [activeView, setActiveView] = useState<AppView>(initialRoute.view);
  const [docSlug, setDocSlug] = useState<string>(initialRoute.docSlug);
  const [playgroundTab, setPlaygroundTab] = useState<"preview" | "code">("preview");

  const engineRef = useRef<AnyOxPage | null>(null);
  const docRef = useRef<AnyOxPageHandle | null>(null);
  const openSeqRef = useRef<number>(0);
  const renderSeqRef = useRef<number>(0);
  const coreFontsPromiseRef = useRef<Promise<void> | null>(null);
  const extendedFontsPromiseRef = useRef<Promise<void> | null>(null);
  const loadedFontUrlsRef = useRef<Set<string>>(new Set());
  const initialSampleBytesRef = useRef<Promise<Uint8Array | null> | null>(null);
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
  const [unsupportedNotice, setUnsupportedNotice] = useState<{
    filename: string;
    ext: "pdf" | "ofd";
  } | null>(null);
  const [passwordPrompt, setPasswordPrompt] = useState<{
    filename: string;
    bytes: Uint8Array;
    sampleId: string;
    initialPage: number;
    invalidAttempt: boolean;
  } | null>(null);
  const [timing, setTiming] = useState<{ openMs: string | null; renderMs: string } | null>(null);
  const [fontFaceCount, setFontFaceCount] = useState<number>(0);
  const [systemFontState, setSystemFontState] = useState<"idle" | "syncing" | "synced" | "denied" | "empty">("idle");
  const [fontActionFeedback, setFontActionFeedback] = useState<boolean>(false);
  const [customFontsUploaded, setCustomFontsUploaded] = useState<boolean>(false);
  const [syncedFontSummary, setSyncedFontSummary] = useState<{ count: number; families: string[] } | null>(null);
  const [fontBannerDismissed, setFontBannerDismissed] = useState<boolean>(false);
  const [showFontGuideModal, setShowFontGuideModal] = useState<boolean>(false);
  const [fontGuideHandled, setFontGuideHandled] = useState<boolean>(false);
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
    async (
      doc: AnyOxPageHandle,
      pageIdx: number,
      sheetIdx: number,
      mode: "print" | "viewport",
      openMs: string | null = null,
    ) => {
      const seq = ++renderSeqRef.current;
      const t0 = performance.now();
      const svg =
        doc.kind === "xlsx" && mode === "viewport"
          ? await doc.renderSheetViewportSvg(sheetIdx, {
              scrollX: 0,
              scrollY: 0,
              widthPt: 920,
              heightPt: 520,
            })
          : await doc.renderPageSvg(pageIdx);
      if (seq !== renderSeqRef.current || docRef.current !== doc) return;
      const renderMs = (performance.now() - t0).toFixed(1);
      setSvgHtml(svg);
      setTiming({ openMs, renderMs });
    },
    [],
  );

  const openBytes = useCallback(
    async (
      filename: string,
      bytes: Uint8Array,
      sampleId = "",
      initialPage = 0,
      password?: string,
      providedSeq?: number,
    ) => {
      const engine = engineRef.current;
      if (!engine) return;
      const seq = providedSeq ?? ++openSeqRef.current;
      setLoadingMessage(UI_COPY[lang].parsing(filename));
      setErrorMessage(null);
      setUnsupportedNotice(null);
      try {
        if (docRef.current) {
          const prevDoc = docRef.current;
          docRef.current = null;
          await prevDoc.dispose();
        }
        if (seq !== openSeqRef.current || engineRef.current !== engine) return;
        const t0 = performance.now();
        const doc = await engine.open(filename, bytes, password);
        const openMs = (performance.now() - t0).toFixed(1);
        if (seq !== openSeqRef.current || engineRef.current !== engine) {
          await doc.dispose();
          return;
        }
        docRef.current = doc;
        setPasswordPrompt(null);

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
        thumbnailsRef.current = {};
        setThumbnails({});

        // Paint the active page first for fastest off-main-thread First Paint
        await renderPageFromDoc(doc, targetPage, 0, "print", openMs);
        if (seq !== openSeqRef.current || docRef.current !== doc) return;
        setLoadingMessage(null);

        // Preload thumbnails asynchronously in the worker without blocking UI interaction
        if (doc.pageCount > 1) {
          void (async () => {
            const preloadEnd = Math.min(doc.pageCount, 12);
            const indices: number[] = [];
            for (let i = 0; i < preloadEnd; i++) indices.push(i);
            if (targetPage >= preloadEnd && targetPage < doc.pageCount) {
              indices.push(targetPage);
            }
            for (const idx of indices) {
              if (docRef.current !== doc || seq !== openSeqRef.current) return;
              try {
                const svg = await doc.renderPageSvg(idx);
                if (docRef.current !== doc || seq !== openSeqRef.current) return;
                setThumbnails((prev) => {
                  if (prev[idx] !== undefined) return prev;
                  const next = { ...prev, [idx]: svg };
                  thumbnailsRef.current = next;
                  return next;
                });
              } catch {
                return;
              }
            }
          })();
        }
      } catch (err) {
        if (seq !== openSeqRef.current) return;
        setLoadingMessage(null);
        const msg = err instanceof Error ? err.message : String(err);
        const lower = msg.toLowerCase();
        if (lower.includes("password required") || lower.includes("invalid password")) {
          setPasswordPrompt({
            filename,
            bytes,
            sampleId,
            initialPage,
            invalidAttempt: Boolean(password) || lower.includes("invalid password"),
          });
          setErrorMessage(null);
        } else {
          setPasswordPrompt(null);
          setErrorMessage(UI_COPY[lang].parseFailed(filename, msg));
        }
      }
    },
    [lang, renderPageFromDoc],
  );

  const openBytesRef = useRef<typeof openBytes | null>(null);
  openBytesRef.current = openBytes;

  const loadCatalogSample = useCallback(
    async (sampleId: string, pageOverride?: number) => {
      const seq = ++openSeqRef.current;
      const entry = SHOWCASE_CATALOG.find((item) => item.id === sampleId) ?? SHOWCASE_CATALOG[0];
      const prefetched =
        initialSampleBytesRef.current && sampleId === getPrimarySampleIdForKind("pptx", lang)
          ? initialSampleBytesRef.current
          : null;
      if (prefetched) initialSampleBytesRef.current = null;
      const bytes = (prefetched ? await prefetched : null) ?? (await fetchCachedBytes(assetUrl(`samples/${entry.file}`)));
      if (!bytes || seq !== openSeqRef.current) return;
      await openBytes(entry.file, bytes, entry.id, pageOverride ?? entry.initialPage, undefined, seq);
    },
    [lang, openBytes],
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

  const loadFontSpecsIntoEngine = useCallback(
    async (
      specs: Array<{ url: string; cssFamily?: string; cssWeight?: string }>,
    ): Promise<number> => {
      const instance = engineRef.current;
      if (!instance) return 0;
      const pending = specs.filter((s) => !loadedFontUrlsRef.current.has(s.url));
      if (pending.length === 0) return instance.fontFaceCount;

      const fetched = await Promise.all(
        pending.map(async ({ url, cssFamily, cssWeight }) => {
          const buf = await fetchCachedBytes(url);
          if (!buf) return null;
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
          return { url, buf };
        }),
      );
      if (engineRef.current !== instance) return instance.fontFaceCount;
      let total = instance.fontFaceCount;
      for (const item of fetched) {
        if (item && !loadedFontUrlsRef.current.has(item.url)) {
          loadedFontUrlsRef.current.add(item.url);
          total = await instance.loadFont(item.buf);
        }
      }
      setFontFaceCount(total);
      return total;
    },
    [],
  );

  // Stage 1 (Idle after first paint): Core Office Latin + Math + CJK fallback (~8.5 MB, cached permanently)
  const ensureCoreFontsLoaded = useCallback((): Promise<void> => {
    if (coreFontsPromiseRef.current) return coreFontsPromiseRef.current;
    const job = (async () => {
      const total = await loadFontSpecsIntoEngine([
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
        { url: assetUrl("oxpage-assets/fonts/DroidSansCJK-Common.ttf"), cssFamily: "OxPage CJK", cssWeight: "400" },
      ]);
      const prev = lastOpenedRef.current;
      if (prev && prev.fontCount < total) {
        await openBytesRef.current?.(prev.filename, prev.bytes, prev.sampleId, prev.page);
      }

      // Automatic silent OS font sync for returning desktop Chrome/Edge visitors who already granted permission
      const instance = engineRef.current;
      if (instance && (await isLocalFontAccessGranted())) {
        setSystemFontState("syncing");
        const res = await syncLocalOfficeFonts((bytes) => instance.loadFont(bytes));
        if (engineRef.current !== instance) return;
        const sysTotal = instance.fontFaceCount;
        setFontFaceCount(sysTotal);
        if (!res.denied && res.loadedBlobs > 0) {
          setSystemFontState("synced");
          setSyncedFontSummary({ count: res.matchedFamilies, families: res.familySample });
          const prevSys = lastOpenedRef.current;
          if (prevSys && prevSys.fontCount < sysTotal) {
            await openBytesRef.current?.(prevSys.filename, prevSys.bytes, prevSys.sampleId, prevSys.page);
          }
        } else {
          setSystemFontState("idle");
        }
      }
    })();
    coreFontsPromiseRef.current = job;
    return job;
  }, [loadFontSpecsIntoEngine]);

  // Stage 2 (On-demand ONLY for local user files): Proportional Japanese & CJK Serif fonts (13.7 MB)
  // Skipped on initial demo load to save 13.7 MB of first-visit bandwidth.
  const ensureExtendedCjkFontsLoaded = useCallback((): Promise<void> => {
    if (extendedFontsPromiseRef.current) return extendedFontsPromiseRef.current;
    const job = (async () => {
      await ensureCoreFontsLoaded();
      const total = await loadFontSpecsIntoEngine([
        { url: assetUrl("oxpage-assets/fonts/DroidSansFallbackFull.ttf"), cssFamily: "OxPage CJK Full", cssWeight: "400" },
        { url: assetUrl("oxpage-assets/fonts/ipagp.ttf"), cssFamily: "IPAPGothic", cssWeight: "400" },
        { url: assetUrl("oxpage-assets/fonts/ipamp.ttf"), cssFamily: "IPAPMincho", cssWeight: "400" },
      ]);
      const prev = lastOpenedRef.current;
      if (prev && prev.fontCount < total) {
        await openBytesRef.current?.(prev.filename, prev.bytes, prev.sampleId, prev.page);
      }
    })();
    extendedFontsPromiseRef.current = job;
    return job;
  }, [ensureCoreFontsLoaded, loadFontSpecsIntoEngine]);

  // Boot WASM engine + prefetch initial sample in parallel for fastest possible First Paint
  useEffect(() => {
    let cancelled = false;
    const initialEntry =
      SHOWCASE_CATALOG.find((item) => item.id === getPrimarySampleIdForKind("pptx", lang)) ??
      SHOWCASE_CATALOG[0];
    initialSampleBytesRef.current = fetchCachedBytes(assetUrl(`samples/${initialEntry.file}`));

    let rawWorker: Worker | null = null;
    (async () => {
      try {
        let instance: AnyOxPage;
        if (typeof Worker !== "undefined") {
          try {
            rawWorker = new OxPageWorkerModule();
            instance = await createOxPageWorker({
              worker: rawWorker,
            });
          } catch {
            rawWorker?.terminate();
            rawWorker = null;
            // Graceful fallback to main-thread WASM if Worker is blocked by strict CSP
            instance = await createOxPage();
          }
        } else {
          instance = await createOxPage();
        }
        if (cancelled) {
          await instance.dispose();
          rawWorker?.terminate();
          rawWorker = null;
          return;
        }
        engineRef.current = instance;
        setFontFaceCount(instance.fontFaceCount);
        setEngineReady(true);
      } catch (err) {
        rawWorker?.terminate();
        rawWorker = null;
        if (!cancelled) {
          setLoadingMessage(null);
          setErrorMessage(err instanceof Error ? err.message : String(err));
        }
      }
    })();
    return () => {
      cancelled = true;
      ++openSeqRef.current;
      ++renderSeqRef.current;
      const d = docRef.current;
      docRef.current = null;
      const e = engineRef.current;
      engineRef.current = null;
      const w = rawWorker;
      rawWorker = null;
      void (async () => {
        await d?.dispose();
        await e?.dispose();
        w?.terminate();
      })();
    };
  }, []);

  const ensureFontsAndRelayoutIfNeeded = useCallback(async () => {
    await ensureCoreFontsLoaded();
    const engine = engineRef.current;
    const prev = lastOpenedRef.current;
    if (engine && prev && prev.fontCount < engine.fontFaceCount) {
      await openBytes(prev.filename, prev.bytes, prev.sampleId, currentPage);
    }
  }, [currentPage, ensureCoreFontsLoaded, openBytes]);

  // Load initial sample immediately once WASM engine is ready, THEN preload core fonts during idle time
  const initialLoadedRef = useRef(false);
  useEffect(() => {
    if (engineReady && !initialLoadedRef.current) {
      initialLoadedRef.current = true;
      void (async () => {
        await loadCatalogSample(getPrimarySampleIdForKind("pptx", lang));
        // Defer background font warm-up until after first slide is painted on screen
        const kickOff = () => {
          void ensureCoreFontsLoaded();
        };
        if (typeof window !== "undefined" && "requestIdleCallback" in window) {
          (window as unknown as { requestIdleCallback: (cb: () => void, opts?: { timeout: number }) => void }).requestIdleCallback(
            kickOff,
            { timeout: 1200 },
          );
        } else {
          setTimeout(kickOff, 350);
        }
      })();
    }
  }, [engineReady, ensureCoreFontsLoaded, lang, loadCatalogSample]);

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
        void renderPageFromDoc(docRef.current, next, currentSheet, sheetMode);
      } else if (e.key === "ArrowLeft" && currentPage > 0) {
        const prev = currentPage - 1;
        setCurrentPage(prev);
        void renderPageFromDoc(docRef.current, prev, currentSheet, sheetMode);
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
    void (async () => {
      try {
        const svg = await doc.renderPageSvg(pageIdx);
        if (docRef.current !== doc) return;
        setThumbnails((prev) => {
          if (prev[pageIdx] !== undefined) return prev;
          const next = { ...prev, [pageIdx]: svg };
          thumbnailsRef.current = next;
          return next;
        });
      } catch {
        // ignore if doc disposed mid-render
      }
    })();
  }, []);

  const handleSelectPage = (idx: number) => {
    if (!docRef.current) return;
    setCurrentPage(idx);
    handleRequestThumbnail(idx);
    void renderPageFromDoc(docRef.current, idx, currentSheet, sheetMode);
  };

  const handleSelectSheet = (idx: number) => {
    if (!docRef.current) return;
    setCurrentSheet(idx);
    setSheetMode("viewport");
    void renderPageFromDoc(docRef.current, currentPage, idx, "viewport");
  };

  const handleChangeSheetMode = (mode: "print" | "viewport") => {
    if (!docRef.current) return;
    setSheetMode(mode);
    void renderPageFromDoc(docRef.current, currentPage, currentSheet, mode);
  };

  const handleOpenLocalFile = async (file: File) => {
    navigate("playground");
    setPlaygroundTab("preview");
    const lowerName = file.name.toLowerCase();
    if (lowerName.endsWith(".pdf") || lowerName.endsWith(".ofd")) {
      setLoadingMessage(null);
      setErrorMessage(null);
      setPasswordPrompt(null);
      setUnsupportedNotice({
        filename: file.name,
        ext: lowerName.endsWith(".ofd") ? "ofd" : "pdf",
      });
      return;
    }
    setUnsupportedNotice(null);
    setFontBannerDismissed(false);
    await openBytes(file.name, new Uint8Array(await file.arrayBuffer()), "");
    if (systemFontState !== "synced" && !customFontsUploaded) {
      void ensureExtendedCjkFontsLoaded();
      if (!fontGuideHandled) {
        setShowFontGuideModal(true);
      }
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
    setFontGuideHandled(true);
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
      setFontGuideHandled(true);
      setShowFontGuideModal(false);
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
      const prev = lastOpenedRef.current;
      if (prev) {
        await openBytes(prev.filename, prev.bytes, prev.sampleId, currentPage);
      }
    } catch {
      setSystemFontState("idle");
      setShowFontGuideModal(false);
    }
  };

  const handleExportPng = async () => {
    if (!docRef.current) return;
    await ensureFontsAndRelayoutIfNeeded();
    if (!docRef.current) return;
    const png = await docRef.current.renderPagePng(currentPage, 150);
    downloadBlob(png, `${activeFilename}.page-${currentPage + 1}.png`, "image/png");
  };

  const handleExportPdf = async () => {
    if (!docRef.current) return;
    await ensureFontsAndRelayoutIfNeeded();
    if (!docRef.current) return;
    const pdf = await docRef.current.exportPdf();
    downloadBlob(pdf, `${activeFilename}.pdf`, "application/pdf");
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
              unsupportedNotice={unsupportedNotice}
              onDismissUnsupportedNotice={() => setUnsupportedNotice(null)}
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
              onOpen3dShowcase={() => void loadCatalogSample("oxpage-modern-charts", 3)}
              passwordPrompt={passwordPrompt ? { filename: passwordPrompt.filename, invalidAttempt: passwordPrompt.invalidAttempt } : null}
              onSubmitPassword={(pwd) => {
                if (!passwordPrompt) return;
                void openBytes(
                  passwordPrompt.filename,
                  passwordPrompt.bytes,
                  passwordPrompt.sampleId,
                  passwordPrompt.initialPage,
                  pwd,
                );
              }}
              onCancelPassword={() => setPasswordPrompt(null)}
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
              © 2026–2027 <strong className="text-foreground">oxpage</strong> · v0.9.0 · {c.footerCopy}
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
                href="https://www.npmjs.com/package/oxpage"
                target="_blank"
                rel="noreferrer"
                className="hover:text-foreground"
              >
                npm ↗
              </a>
              <a
                href="https://crates.io/crates/oxpage"
                target="_blank"
                rel="noreferrer"
                className="hover:text-foreground"
              >
                crates.io ↗
              </a>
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
          onClose={() => {
            setFontGuideHandled(true);
            setShowFontGuideModal(false);
          }}
        />
      </div>
    </TooltipProvider>
  );
}

export default App;
