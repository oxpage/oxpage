import {
  createElement,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
  type FormEvent,
  type ReactNode,
} from "react";
import type { FontSource, OxPageKind } from "./index.js";
import {
  createOxPageEngine,
  INITIAL_VIEWER_STATE,
  OxPageSessionController,
  type OxPageEngineInitOptions,
  type OxPageEngineLike,
  type OxPageSheetMode,
  type OxPageSource,
  type OxPageViewerOptions,
  type OxPageViewerState,
} from "./viewer-core.js";

export type {
  OxPageEngineInitOptions,
  OxPageEngineLike,
  OxPageSheetMode,
  OxPageSource,
  OxPageViewerOptions,
  OxPageViewerState,
};

export interface UseOxPageResult {
  engine: OxPageEngineLike | null;
  ready: boolean;
  error: string | null;
  fontFaceCount: number;
  loadFont: (source: FontSource) => Promise<number>;
}

/**
 * React 18/19 StrictMode- & SSR-safe hook that initializes and manages a reusable
 * `oxpage` WASM engine (main-thread or Web Worker) and disposes it automatically on unmount.
 */
export function useOxPage(options: OxPageEngineInitOptions = {}): UseOxPageResult {
  const [engine, setEngine] = useState<OxPageEngineLike | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [fontFaceCount, setFontFaceCount] = useState(0);
  const optionsRef = useRef(options);
  optionsRef.current = options;

  useEffect(() => {
    let active = true;
    let created: OxPageEngineLike | null = null;
    setError(null);

    createOxPageEngine(optionsRef.current)
      .then((instance) => {
        if (!active) {
          void instance.dispose();
          return;
        }
        created = instance;
        setEngine(instance);
        setFontFaceCount(instance.fontFaceCount);
      })
      .catch((err) => {
        if (active) {
          setError(err instanceof Error ? err.message : String(err));
        }
      });

    return () => {
      active = false;
      setEngine(null);
      if (created) {
        const toDispose = created;
        created = null;
        void toDispose.dispose();
      }
    };
  }, []);

  const loadFont = useCallback(
    async (source: FontSource): Promise<number> => {
      if (!engine) {
        throw new Error("oxpage engine is not ready yet");
      }
      const total = await engine.loadFont(source);
      setFontFaceCount(total);
      return total;
    },
    [engine],
  );

  return {
    engine,
    ready: engine !== null,
    error,
    fontFaceCount,
    loadFont,
  };
}

export interface UseOxPageDocumentOptions extends OxPageViewerOptions {
  /** Password for encrypted OOXML or legacy binary Office files. */
  password?: string;
}

export interface UseOxPageDocumentResult extends OxPageViewerState {
  goToPage: (pageIndex: number) => Promise<void>;
  nextPage: () => Promise<void>;
  prevPage: () => Promise<void>;
  setSheet: (sheetIndex: number) => Promise<void>;
  setSheetMode: (mode: OxPageSheetMode) => Promise<void>;
  setZoom: (zoom: number) => void;
  submitPassword: (password: string) => Promise<void>;
  close: () => Promise<void>;
  loadFont: (source: FontSource) => Promise<number>;
  exportPdf: () => Promise<Uint8Array>;
  exportPng: (pageIndex?: number, dpi?: number) => Promise<Uint8Array>;
  downloadPdf: (filename?: string) => Promise<Uint8Array>;
  downloadPng: (pageIndex?: number, dpi?: number, filename?: string) => Promise<Uint8Array>;
  controller: OxPageSessionController | null;
}

function extractSourceDeps(source: OxPageSource | null | undefined): {
  kind: "none" | "url" | "file" | "object";
  key: string | null;
  ref: unknown;
} {
  if (!source) {
    return { kind: "none", key: null, ref: null };
  }
  if (typeof source === "string") {
    return { kind: "url", key: source, ref: null };
  }
  if (source instanceof URL) {
    return { kind: "url", key: source.href, ref: null };
  }
  if (typeof File !== "undefined" && source instanceof File) {
    return { kind: "file", key: source.name, ref: source };
  }
  if ("data" in source) {
    return { kind: "object", key: source.filename, ref: source.data };
  }
  return { kind: "file", key: null, ref: source };
}

/**
 * Headless React hook for reactive Office document preview, pagination, spreadsheet viewports,
 * encrypted password unlock, and client-side vector PDF 1.7 / PNG export.
 */
export function useOxPageDocument(
  source: OxPageSource | null | undefined,
  options: UseOxPageDocumentOptions = {},
): UseOxPageDocumentResult {
  const controllerRef = useRef<OxPageSessionController | null>(null);
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const sourceRef = useRef(source);
  sourceRef.current = source;

  const [controller, setController] = useState<OxPageSessionController | null>(null);

  useEffect(() => {
    const ctrl = new OxPageSessionController(optionsRef.current);
    controllerRef.current = ctrl;
    setController(ctrl);
    return () => {
      controllerRef.current = null;
      setController(null);
      void ctrl.dispose();
    };
  }, [options.engine]);

  const subscribe = useCallback(
    (onStoreChange: () => void) => {
      if (!controller) return () => {};
      return controller.subscribe(onStoreChange);
    },
    [controller],
  );

  const getSnapshot = useCallback(
    () => controller?.getState() ?? INITIAL_VIEWER_STATE,
    [controller],
  );

  const state = useSyncExternalStore(subscribe, getSnapshot, () => INITIAL_VIEWER_STATE);

  const srcDeps = extractSourceDeps(source);

  useEffect(() => {
    if (!controller) return;
    const activeSource = sourceRef.current;
    if (!activeSource) {
      void controller.close();
      return;
    }
    void controller.open(activeSource, {
      password: optionsRef.current.password,
      page: optionsRef.current.initialPage,
      sheet: optionsRef.current.initialSheet,
      sheetMode: optionsRef.current.initialSheetMode,
    });
  }, [controller, srcDeps.kind, srcDeps.key, srcDeps.ref, options.password]);

  const actions = useMemo(
    () => ({
      goToPage: async (idx: number) => {
        await controllerRef.current?.setPage(idx);
      },
      nextPage: async () => {
        await controllerRef.current?.nextPage();
      },
      prevPage: async () => {
        await controllerRef.current?.prevPage();
      },
      setSheet: async (idx: number) => {
        await controllerRef.current?.setSheet(idx);
      },
      setSheetMode: async (mode: OxPageSheetMode) => {
        await controllerRef.current?.setSheetMode(mode);
      },
      setZoom: (zoom: number) => {
        controllerRef.current?.setZoom(zoom);
      },
      submitPassword: async (password: string) => {
        await controllerRef.current?.submitPassword(password);
      },
      close: async () => {
        await controllerRef.current?.close();
      },
      loadFont: async (font: FontSource) => {
        if (!controllerRef.current) return 0;
        return controllerRef.current.loadFont(font);
      },
      exportPdf: async () => {
        if (!controllerRef.current) throw new Error("oxpage controller not mounted");
        return controllerRef.current.exportPdf();
      },
      exportPng: async (pageIndex?: number, dpi = 150) => {
        if (!controllerRef.current) throw new Error("oxpage controller not mounted");
        return controllerRef.current.exportPng(pageIndex, dpi);
      },
      downloadPdf: async (filename?: string) => {
        if (!controllerRef.current) throw new Error("oxpage controller not mounted");
        return controllerRef.current.downloadPdf(filename);
      },
      downloadPng: async (pageIndex?: number, dpi = 150, filename?: string) => {
        if (!controllerRef.current) throw new Error("oxpage controller not mounted");
        return controllerRef.current.downloadPng(pageIndex, dpi, filename);
      },
    }),
    [],
  );

  return {
    ...state,
    ...actions,
    controller,
  };
}

export interface OxPageViewerProps extends UseOxPageDocumentOptions {
  /** Document source: `File`, remote URL string, `URL`, or `{ filename, data }`. */
  src: OxPageSource | null | undefined;
  /** Controlled 0-indexed page/slide number. */
  page?: number;
  /** Controlled zoom scale (`0.5`..`2.5`). */
  zoom?: number;
  /** Show the built-in toolbar (pagination, sheets, zoom, Export PDF/PNG). Defaults to `true`. */
  toolbar?: boolean;
  /** Custom CSS class on the root container. */
  className?: string;
  /** Custom inline styles on the root container. */
  style?: CSSProperties;
  /** Fired when a document finishes loading. */
  onLoaded?: (info: { filename: string; kind: OxPageKind; pageCount: number; sheetNames: readonly string[] }) => void;
  /** Fired when the active page changes. */
  onPageChange?: (pageIndex: number) => void;
  /** Fired when opening or rendering fails. */
  onError?: (error: string) => void;
  /** Fired when an encrypted document requests a password. */
  onPasswordRequired?: (info: { filename: string; invalidAttempt: boolean }) => void;
  /** Optional custom toolbar renderer replacing the default toolbar. */
  renderToolbar?: (ctx: UseOxPageDocumentResult) => ReactNode;
  /** Optional custom loading indicator. */
  renderLoading?: () => ReactNode;
  /** Optional custom error display. */
  renderError?: (message: string) => ReactNode;
}

const STYLES = {
  root: {
    display: "flex",
    flexDirection: "column",
    border: "1px solid #e2e8f0",
    borderRadius: "12px",
    overflow: "hidden",
    backgroundColor: "#f8fafc",
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
    color: "#0f172a",
  } satisfies CSSProperties,
  toolbar: {
    display: "flex",
    flexWrap: "wrap",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "8px",
    padding: "8px 12px",
    backgroundColor: "#ffffff",
    borderBottom: "1px solid #e2e8f0",
    fontSize: "13px",
  } satisfies CSSProperties,
  group: {
    display: "inline-flex",
    alignItems: "center",
    gap: "6px",
    flexWrap: "wrap",
  } satisfies CSSProperties,
  button: {
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    height: "30px",
    padding: "0 10px",
    borderRadius: "6px",
    border: "1px solid #cbd5e1",
    backgroundColor: "#ffffff",
    color: "#0f172a",
    fontSize: "12px",
    fontWeight: 500,
    cursor: "pointer",
  } satisfies CSSProperties,
  primaryButton: {
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    height: "30px",
    padding: "0 12px",
    borderRadius: "6px",
    border: "1px solid #2563eb",
    backgroundColor: "#2563eb",
    color: "#ffffff",
    fontSize: "12px",
    fontWeight: 600,
    cursor: "pointer",
  } satisfies CSSProperties,
  stage: {
    flex: 1,
    overflow: "auto",
    padding: "20px",
    display: "flex",
    justifyContent: "center",
    alignItems: "flex-start",
    minHeight: "360px",
  } satisfies CSSProperties,
  pageHost: {
    backgroundColor: "#ffffff",
    boxShadow: "0 8px 24px rgba(15, 23, 42, 0.08)",
    borderRadius: "6px",
    transformOrigin: "top center",
    lineHeight: 0,
  } satisfies CSSProperties,
  card: {
    margin: "auto",
    maxWidth: "380px",
    width: "100%",
    padding: "20px",
    borderRadius: "12px",
    backgroundColor: "#ffffff",
    border: "1px solid #e2e8f0",
    boxShadow: "0 8px 24px rgba(15, 23, 42, 0.08)",
  } satisfies CSSProperties,
};

/**
 * Drop-in React component for zero-backend Office document preview (DOCX, PPTX, XLSX, CSV,
 * WPS, legacy Office, RTF & ODF) with built-in pagination, sheet tabs, zoom, password unlock,
 * and pure-Rust vector PDF 1.7 / PNG export.
 */
export function OxPageViewer(props: OxPageViewerProps): ReactNode {
  const {
    src,
    page,
    zoom,
    toolbar = true,
    className,
    style,
    onLoaded,
    onPageChange,
    onError,
    onPasswordRequired,
    renderToolbar,
    renderLoading,
    renderError,
    ...docOptions
  } = props;

  const doc = useOxPageDocument(src, {
    ...docOptions,
    initialPage: page ?? docOptions.initialPage,
    initialZoom: zoom ?? docOptions.initialZoom,
  });

  const [pwdInput, setPwdInput] = useState("");
  const lastLoadedRef = useRef<string>("");

  useEffect(() => {
    if (page !== undefined && doc.pageCount > 0 && page !== doc.currentPage) {
      void doc.goToPage(page);
    }
  }, [page, doc.pageCount, doc.currentPage, doc.goToPage]);

  useEffect(() => {
    if (zoom !== undefined && Math.abs(zoom - doc.zoom) > 1e-3) {
      doc.setZoom(zoom);
    }
  }, [zoom, doc.zoom, doc.setZoom]);

  useEffect(() => {
    if (doc.kind && doc.pageCount > 0 && !doc.loading) {
      const sig = `${doc.filename}:${doc.kind}:${doc.pageCount}:${doc.openMs ?? ""}`;
      if (sig !== lastLoadedRef.current) {
        lastLoadedRef.current = sig;
        onLoaded?.({
          filename: doc.filename,
          kind: doc.kind,
          pageCount: doc.pageCount,
          sheetNames: doc.sheetNames,
        });
      }
    }
  }, [doc.filename, doc.kind, doc.pageCount, doc.sheetNames, doc.loading, doc.openMs, onLoaded]);

  useEffect(() => {
    if (doc.error) {
      onError?.(doc.error);
    }
  }, [doc.error, onError]);

  useEffect(() => {
    if (doc.passwordRequired) {
      onPasswordRequired?.({
        filename: doc.filename,
        invalidAttempt: doc.invalidPassword,
      });
    }
  }, [doc.passwordRequired, doc.invalidPassword, doc.filename, onPasswordRequired]);

  const handlePageChange = useCallback(
    async (next: number) => {
      await doc.goToPage(next);
      onPageChange?.(next);
    },
    [doc, onPageChange],
  );

  const handlePasswordSubmit = useCallback(
    (e: FormEvent) => {
      e.preventDefault();
      if (!pwdInput.trim()) return;
      void doc.submitPassword(pwdInput);
      setPwdInput("");
    },
    [doc, pwdInput],
  );

  const hasDoc = doc.pageCount > 0 && !doc.loading && !doc.error && !doc.passwordRequired;
  const isViewport = doc.kind === "xlsx" && doc.sheetMode === "viewport";

  const toolbarNode = !toolbar
    ? null
    : renderToolbar
      ? renderToolbar(doc)
      : createElement(
          "div",
          { style: STYLES.toolbar, "data-oxpage-toolbar": "" },
          createElement(
            "div",
            { style: STYLES.group },
            createElement(
              "button",
              {
                type: "button",
                style: STYLES.button,
                disabled: !hasDoc || isViewport || doc.currentPage <= 0,
                onClick: () => void handlePageChange(doc.currentPage - 1),
              },
              "Prev",
            ),
            createElement(
              "span",
              { style: { minWidth: "56px", textAlign: "center", fontVariantNumeric: "tabular-nums" } },
              hasDoc
                ? isViewport
                  ? `Sheet ${doc.currentSheet + 1}`
                  : `${doc.currentPage + 1} / ${doc.pageCount}`
                : "—",
            ),
            createElement(
              "button",
              {
                type: "button",
                style: STYLES.button,
                disabled: !hasDoc || isViewport || doc.currentPage + 1 >= doc.pageCount,
                onClick: () => void handlePageChange(doc.currentPage + 1),
              },
              "Next",
            ),
            doc.kind === "xlsx" && doc.sheetNames.length > 0
              ? createElement(
                  "div",
                  { style: STYLES.group },
                  ...doc.sheetNames.map((name, idx) =>
                    createElement(
                      "button",
                      {
                        key: `${name}-${idx}`,
                        type: "button",
                        style:
                          isViewport && doc.currentSheet === idx
                            ? STYLES.primaryButton
                            : STYLES.button,
                        onClick: () => void doc.setSheet(idx),
                      },
                      name,
                    ),
                  ),
                  createElement(
                    "button",
                    {
                      type: "button",
                      style: STYLES.button,
                      onClick: () => void doc.setSheetMode(isViewport ? "print" : "viewport"),
                    },
                    isViewport ? "Pages" : "Viewport",
                  ),
                )
              : null,
          ),
          createElement(
            "div",
            { style: STYLES.group },
            createElement(
              "button",
              {
                type: "button",
                style: STYLES.button,
                disabled: !hasDoc || doc.zoom <= 0.5,
                onClick: () => doc.setZoom(doc.zoom - 0.15),
              },
              "−",
            ),
            createElement(
              "span",
              { style: { minWidth: "42px", textAlign: "center", fontVariantNumeric: "tabular-nums" } },
              `${Math.round(doc.zoom * 100)}%`,
            ),
            createElement(
              "button",
              {
                type: "button",
                style: STYLES.button,
                disabled: !hasDoc || doc.zoom >= 2.5,
                onClick: () => doc.setZoom(doc.zoom + 0.15),
              },
              "+",
            ),
            createElement(
              "button",
              {
                type: "button",
                style: STYLES.button,
                disabled: !hasDoc,
                onClick: () => void doc.downloadPng(),
              },
              "PNG",
            ),
            createElement(
              "button",
              {
                type: "button",
                style: STYLES.primaryButton,
                disabled: !hasDoc,
                onClick: () => void doc.downloadPdf(),
              },
              "PDF",
            ),
          ),
        );

  let bodyNode: ReactNode;
  if (doc.passwordRequired) {
    bodyNode = createElement(
      "form",
      { style: STYLES.card, onSubmit: handlePasswordSubmit },
      createElement(
        "div",
        { style: { fontWeight: 700, fontSize: "15px", marginBottom: "6px" } },
        "Password-Protected Document",
      ),
      createElement(
        "div",
        { style: { fontSize: "12.5px", color: "#64748b", marginBottom: "12px" } },
        `"${doc.filename}" is decrypted 100% locally in WebAssembly.`,
      ),
      createElement("input", {
        type: "password",
        value: pwdInput,
        placeholder: "Enter document password",
        onChange: (e: { target: { value: string } }) => setPwdInput(e.target.value),
        style: {
          width: "100%",
          boxSizing: "border-box",
          height: "36px",
          padding: "0 10px",
          borderRadius: "8px",
          border: "1px solid #cbd5e1",
          marginBottom: "10px",
          fontSize: "13px",
        },
      }),
      doc.invalidPassword
        ? createElement(
            "div",
            { style: { color: "#dc2626", fontSize: "12px", marginBottom: "8px" } },
            "Invalid password. Please try again.",
          )
        : null,
      createElement(
        "button",
        { type: "submit", style: { ...STYLES.primaryButton, width: "100%", height: "34px" } },
        "Decrypt Locally",
      ),
    );
  } else if (doc.loading) {
    bodyNode = renderLoading
      ? renderLoading()
      : createElement(
          "div",
          { style: { margin: "auto", color: "#64748b", fontSize: "13px" } },
          "Rendering document in WebAssembly...",
        );
  } else if (doc.error) {
    bodyNode = renderError
      ? renderError(doc.error)
      : createElement(
          "div",
          { style: { margin: "auto", color: "#dc2626", fontSize: "13px" } },
          doc.error,
        );
  } else if (doc.svg) {
    bodyNode = createElement("div", {
      style: { ...STYLES.pageHost, transform: `scale(${doc.zoom})` },
      dangerouslySetInnerHTML: { __html: doc.svg },
    });
  } else {
    bodyNode = createElement(
      "div",
      { style: { margin: "auto", color: "#94a3b8", fontSize: "13px" } },
      "No document loaded",
    );
  }

  return createElement(
    "div",
    {
      className,
      style: { ...STYLES.root, ...style },
      "data-oxpage-viewer": "",
    },
    toolbarNode,
    createElement("div", { style: STYLES.stage, "data-oxpage-stage": "" }, bodyNode),
  );
}
