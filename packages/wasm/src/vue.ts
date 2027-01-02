import {
  computed,
  defineComponent,
  h,
  onScopeDispose,
  ref,
  shallowRef,
  toValue,
  watch,
  type ComputedRef,
  type MaybeRefOrGetter,
  type PropType,
  type Ref,
  type ShallowRef,
} from "vue";
import type { FontSource, OxPageKind } from "./index.js";
import {
  createOxPageEngine,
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

export interface UseOxPageReturn {
  /** Stored in `shallowRef` so Vue never wraps the WASM engine class in a reactive Proxy. */
  engine: ShallowRef<OxPageEngineLike | null>;
  ready: ComputedRef<boolean>;
  error: Ref<string | null>;
  fontFaceCount: Ref<number>;
  loadFont: (source: FontSource) => Promise<number>;
  dispose: () => Promise<void>;
}

/**
 * Vue 3 composable that initializes a reusable `oxpage` WASM engine in a `shallowRef`
 * (preventing Proxy interference with WebAssembly private fields) and disposes it via `onScopeDispose`.
 * Safe during SSR: skips browser-default WASM auto-init when `window` is undefined unless explicit
 * `wasm` or `worker` options are provided.
 */
export function useOxPage(options: OxPageEngineInitOptions = {}): UseOxPageReturn {
  const engine = shallowRef<OxPageEngineLike | null>(null);
  const error = ref<string | null>(null);
  const fontFaceCount = ref(0);
  let active = true;

  const canAutoInit =
    typeof window !== "undefined" || options.wasm !== undefined || Boolean(options.worker);

  const initPromise: Promise<OxPageEngineLike | null> = canAutoInit
    ? createOxPageEngine(options)
        .then((instance) => {
          if (!active) {
            void instance.dispose();
            return null;
          }
          engine.value = instance;
          fontFaceCount.value = instance.fontFaceCount;
          return instance;
        })
        .catch((err) => {
          if (active) {
            error.value = err instanceof Error ? err.message : String(err);
          }
          return null;
        })
    : Promise.resolve(null);

  const loadFont = async (source: FontSource): Promise<number> => {
    const instance = engine.value ?? (await initPromise);
    if (!instance) {
      throw new Error("oxpage engine failed to initialize");
    }
    const count = await instance.loadFont(source);
    fontFaceCount.value = count;
    return count;
  };

  const dispose = async (): Promise<void> => {
    active = false;
    const prev = engine.value;
    engine.value = null;
    if (prev) {
      await prev.dispose();
    }
  };

  onScopeDispose(() => {
    void dispose();
  });

  return {
    engine,
    ready: computed(() => engine.value !== null),
    error,
    fontFaceCount,
    loadFont,
    dispose,
  };
}

export interface UseOxPageDocumentOptions extends Omit<OxPageViewerOptions, "engine"> {
  /** Reactive or static password for encrypted OOXML / legacy Office documents. */
  password?: MaybeRefOrGetter<string | undefined>;
  /** Reactive or static shared `oxpage` engine instance. */
  engine?: MaybeRefOrGetter<OxPageEngineLike | null | undefined>;
}

export interface UseOxPageDocumentReturn {
  state: ShallowRef<OxPageViewerState>;
  ready: ComputedRef<boolean>;
  loading: ComputedRef<boolean>;
  error: ComputedRef<string | null>;
  passwordRequired: ComputedRef<boolean>;
  invalidPassword: ComputedRef<boolean>;
  filename: ComputedRef<string>;
  kind: ComputedRef<OxPageKind | null>;
  pageCount: ComputedRef<number>;
  currentPage: ComputedRef<number>;
  sheetNames: ComputedRef<readonly string[]>;
  currentSheet: ComputedRef<number>;
  sheetMode: ComputedRef<OxPageSheetMode>;
  zoom: ComputedRef<number>;
  svg: ComputedRef<string>;
  openMs: ComputedRef<number | null>;
  renderMs: ComputedRef<number | null>;
  fontFaceCount: ComputedRef<number>;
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
  dispose: () => Promise<void>;
  controller: OxPageSessionController;
}

/**
 * Vue 3 reactive document composable supporting `ref`, `computed`, or getter sources.
 * Automatically re-opens on source/password/engine changes and frees WASM memory on scope disposal.
 */
export function useOxPageDocument(
  source: MaybeRefOrGetter<OxPageSource | null | undefined>,
  options: UseOxPageDocumentOptions = {},
): UseOxPageDocumentReturn {
  const createController = (eng: OxPageEngineLike | null | undefined) =>
    new OxPageSessionController({
      ...options,
      engine: eng ?? null,
    });

  let activeController = createController(toValue(options.engine));
  const state = shallowRef<OxPageViewerState>(activeController.getState());
  let unsubscribe = activeController.subscribe((next) => {
    state.value = next;
  });

  const bindController = (eng: OxPageEngineLike | null | undefined) => {
    unsubscribe();
    const prev = activeController;
    activeController = createController(eng);
    state.value = activeController.getState();
    unsubscribe = activeController.subscribe((next) => {
      state.value = next;
    });
    void prev.dispose();
  };

  const canAutoOpen = () =>
    typeof window !== "undefined" ||
    options.wasm !== undefined ||
    Boolean(options.worker) ||
    Boolean(toValue(options.engine));

  watch(
    () => toValue(options.engine),
    (nextEngine, prevEngine) => {
      if (nextEngine === prevEngine) return;
      bindController(nextEngine);
      const currentSrc = toValue(source);
      if (currentSrc && canAutoOpen()) {
        void activeController.open(currentSrc, {
          password: toValue(options.password),
          page: options.initialPage,
          sheet: options.initialSheet,
          sheetMode: options.initialSheetMode,
        });
      }
    },
  );

  watch(
    () => [toValue(source), toValue(options.password)] as const,
    ([nextSource, nextPassword]) => {
      if (!nextSource) {
        void activeController.close();
        return;
      }
      if (!canAutoOpen()) return;
      void activeController.open(nextSource, {
        password: nextPassword,
        page: options.initialPage,
        sheet: options.initialSheet,
        sheetMode: options.initialSheetMode,
      });
    },
    { immediate: true },
  );

  onScopeDispose(() => {
    unsubscribe();
    void activeController.dispose();
  });

  return {
    state,
    ready: computed(() => state.value.ready),
    loading: computed(() => state.value.loading),
    error: computed(() => state.value.error),
    passwordRequired: computed(() => state.value.passwordRequired),
    invalidPassword: computed(() => state.value.invalidPassword),
    filename: computed(() => state.value.filename),
    kind: computed(() => state.value.kind),
    pageCount: computed(() => state.value.pageCount),
    currentPage: computed(() => state.value.currentPage),
    sheetNames: computed(() => state.value.sheetNames),
    currentSheet: computed(() => state.value.currentSheet),
    sheetMode: computed(() => state.value.sheetMode),
    zoom: computed(() => state.value.zoom),
    svg: computed(() => state.value.svg),
    openMs: computed(() => state.value.openMs),
    renderMs: computed(() => state.value.renderMs),
    fontFaceCount: computed(() => state.value.fontFaceCount),
    goToPage: (idx: number) => activeController.setPage(idx),
    nextPage: () => activeController.nextPage(),
    prevPage: () => activeController.prevPage(),
    setSheet: (idx: number) => activeController.setSheet(idx),
    setSheetMode: (mode: OxPageSheetMode) => activeController.setSheetMode(mode),
    setZoom: (z: number) => activeController.setZoom(z),
    submitPassword: async (pwd: string) => {
      await activeController.submitPassword(pwd);
    },
    close: () => activeController.close(),
    loadFont: (font: FontSource) => activeController.loadFont(font),
    exportPdf: () => activeController.exportPdf(),
    exportPng: (pageIndex?: number, dpi = 150) => activeController.exportPng(pageIndex, dpi),
    downloadPdf: (filename?: string) => activeController.downloadPdf(filename),
    downloadPng: (pageIndex?: number, dpi = 150, filename?: string) =>
      activeController.downloadPng(pageIndex, dpi, filename),
    dispose: () => activeController.dispose(),
    get controller() {
      return activeController;
    },
  };
}

const VUE_BTN_STYLE = {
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
  fontWeight: "500",
  cursor: "pointer",
};

const VUE_PRIMARY_BTN_STYLE = {
  ...VUE_BTN_STYLE,
  border: "1px solid #2563eb",
  backgroundColor: "#2563eb",
  color: "#ffffff",
  fontWeight: "600",
};

/**
 * Drop-in Vue 3 component for zero-backend Office document preview (DOCX, PPTX, XLSX, CSV,
 * WPS, legacy Office, RTF & ODF) with `v-model:page`, `v-model:zoom`, built-in toolbar,
 * encrypted file unlock, and vector PDF 1.7 / PNG export.
 */
export const OxPageViewer = defineComponent({
  name: "OxPageViewer",
  props: {
    src: {
      type: [Object, String] as PropType<OxPageSource | null | undefined>,
      default: null,
    },
    password: {
      type: String,
      default: undefined,
    },
    fonts: {
      type: Array as PropType<FontSource[]>,
      default: undefined,
    },
    wasm: {
      type: [String, Object] as PropType<OxPageViewerOptions["wasm"]>,
      default: undefined,
    },
    worker: {
      type: [Boolean, Object] as PropType<OxPageViewerOptions["worker"]>,
      default: false,
    },
    engine: {
      type: Object as PropType<OxPageEngineLike | null>,
      default: null,
    },
    page: {
      type: Number,
      default: undefined,
    },
    zoom: {
      type: Number,
      default: undefined,
    },
    toolbar: {
      type: Boolean,
      default: true,
    },
  },
  emits: {
    loaded: (_payload: {
      filename: string;
      kind: OxPageKind;
      pageCount: number;
      sheetNames: readonly string[];
    }) => true,
    error: (_message: string) => true,
    pageChange: (_page: number) => true,
    passwordRequired: (_payload: { filename: string; invalidAttempt: boolean }) => true,
    "update:page": (_page: number) => true,
    "update:zoom": (_zoom: number) => true,
  },
  setup(props, { emit, expose }) {
    const doc = useOxPageDocument(() => props.src, {
      password: () => props.password,
      fonts: props.fonts,
      wasm: props.wasm,
      worker: props.worker,
      engine: () => props.engine,
      initialPage: props.page,
      initialZoom: props.zoom,
    });

    const pwdInput = ref("");
    let lastLoadedSig = "";

    watch(
      () => props.page,
      (next) => {
        if (next !== undefined && doc.pageCount.value > 0 && next !== doc.currentPage.value) {
          void doc.goToPage(next);
        }
      },
    );

    watch(
      () => props.zoom,
      (next) => {
        if (next !== undefined && Math.abs(next - doc.zoom.value) > 1e-3) {
          doc.setZoom(next);
        }
      },
    );

    watch(
      () => [doc.filename.value, doc.kind.value, doc.pageCount.value, doc.loading.value, doc.openMs.value] as const,
      ([filename, kind, pageCount, loading, openMs]) => {
        if (kind && pageCount > 0 && !loading) {
          const sig = `${filename}:${kind}:${pageCount}:${openMs ?? ""}`;
          if (sig !== lastLoadedSig) {
            lastLoadedSig = sig;
            emit("loaded", {
              filename,
              kind,
              pageCount,
              sheetNames: doc.sheetNames.value,
            });
          }
        }
      },
    );

    watch(doc.error, (msg) => {
      if (msg) emit("error", msg);
    });

    watch(
      () => [doc.passwordRequired.value, doc.invalidPassword.value] as const,
      ([required, invalidAttempt]) => {
        if (required) {
          emit("passwordRequired", { filename: doc.filename.value, invalidAttempt });
        }
      },
    );

    const handleGoPage = async (next: number) => {
      await doc.goToPage(next);
      emit("pageChange", next);
      emit("update:page", next);
    };

    const handleZoom = (next: number) => {
      doc.setZoom(next);
      emit("update:zoom", doc.zoom.value);
    };

    expose({
      goToPage: handleGoPage,
      nextPage: () => handleGoPage(doc.currentPage.value + 1),
      prevPage: () => handleGoPage(doc.currentPage.value - 1),
      setSheet: doc.setSheet,
      setSheetMode: doc.setSheetMode,
      setZoom: handleZoom,
      close: doc.close,
      loadFont: doc.loadFont,
      exportPdf: doc.exportPdf,
      exportPng: doc.exportPng,
      downloadPdf: doc.downloadPdf,
      downloadPng: doc.downloadPng,
    });

    return () => {
      const s = doc.state.value;
      const hasDoc = s.pageCount > 0 && !s.loading && !s.error && !s.passwordRequired;
      const isViewport = s.kind === "xlsx" && s.sheetMode === "viewport";

      const toolbarNode = props.toolbar
        ? h(
            "div",
            {
              "data-oxpage-toolbar": "",
              style: {
                display: "flex",
                flexWrap: "wrap",
                alignItems: "center",
                justifyContent: "space-between",
                gap: "8px",
                padding: "8px 12px",
                backgroundColor: "#ffffff",
                borderBottom: "1px solid #e2e8f0",
                fontSize: "13px",
              },
            },
            [
              h(
                "div",
                { style: { display: "inline-flex", alignItems: "center", gap: "6px", flexWrap: "wrap" } },
                [
                  h(
                    "button",
                    {
                      type: "button",
                      style: VUE_BTN_STYLE,
                      disabled: !hasDoc || isViewport || s.currentPage <= 0,
                      onClick: () => void handleGoPage(s.currentPage - 1),
                    },
                    "Prev",
                  ),
                  h(
                    "span",
                    { style: { minWidth: "56px", textAlign: "center", fontVariantNumeric: "tabular-nums" } },
                    hasDoc
                      ? isViewport
                        ? `Sheet ${s.currentSheet + 1}`
                        : `${s.currentPage + 1} / ${s.pageCount}`
                      : "—",
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      style: VUE_BTN_STYLE,
                      disabled: !hasDoc || isViewport || s.currentPage + 1 >= s.pageCount,
                      onClick: () => void handleGoPage(s.currentPage + 1),
                    },
                    "Next",
                  ),
                  ...(s.kind === "xlsx" && s.sheetNames.length > 0
                    ? [
                        ...s.sheetNames.map((name, idx) =>
                          h(
                            "button",
                            {
                              key: `${name}-${idx}`,
                              type: "button",
                              style:
                                isViewport && s.currentSheet === idx
                                  ? VUE_PRIMARY_BTN_STYLE
                                  : VUE_BTN_STYLE,
                              onClick: () => void doc.setSheet(idx),
                            },
                            name,
                          ),
                        ),
                        h(
                          "button",
                          {
                            type: "button",
                            style: VUE_BTN_STYLE,
                            onClick: () => void doc.setSheetMode(isViewport ? "print" : "viewport"),
                          },
                          isViewport ? "Pages" : "Viewport",
                        ),
                      ]
                    : []),
                ],
              ),
              h(
                "div",
                { style: { display: "inline-flex", alignItems: "center", gap: "6px", flexWrap: "wrap" } },
                [
                  h(
                    "button",
                    {
                      type: "button",
                      style: VUE_BTN_STYLE,
                      disabled: !hasDoc || s.zoom <= 0.5,
                      onClick: () => handleZoom(s.zoom - 0.15),
                    },
                    "−",
                  ),
                  h(
                    "span",
                    { style: { minWidth: "42px", textAlign: "center", fontVariantNumeric: "tabular-nums" } },
                    `${Math.round(s.zoom * 100)}%`,
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      style: VUE_BTN_STYLE,
                      disabled: !hasDoc || s.zoom >= 2.5,
                      onClick: () => handleZoom(s.zoom + 0.15),
                    },
                    "+",
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      style: VUE_BTN_STYLE,
                      disabled: !hasDoc,
                      onClick: () => void doc.downloadPng(),
                    },
                    "PNG",
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      style: VUE_PRIMARY_BTN_STYLE,
                      disabled: !hasDoc,
                      onClick: () => void doc.downloadPdf(),
                    },
                    "PDF",
                  ),
                ],
              ),
            ],
          )
        : null;

      let bodyNode;
      if (s.passwordRequired) {
        bodyNode = h(
          "form",
          {
            style: {
              margin: "auto",
              maxWidth: "380px",
              width: "100%",
              padding: "20px",
              borderRadius: "12px",
              backgroundColor: "#ffffff",
              border: "1px solid #e2e8f0",
            },
            onSubmit: (e: Event) => {
              e.preventDefault();
              if (!pwdInput.value.trim()) return;
              void doc.submitPassword(pwdInput.value);
              pwdInput.value = "";
            },
          },
          [
            h(
              "div",
              { style: { fontWeight: "700", fontSize: "15px", marginBottom: "6px" } },
              "Password-Protected Document",
            ),
            h(
              "div",
              { style: { fontSize: "12.5px", color: "#64748b", marginBottom: "12px" } },
              `"${s.filename}" is decrypted 100% locally in WebAssembly.`,
            ),
            h("input", {
              type: "password",
              value: pwdInput.value,
              placeholder: "Enter document password",
              onInput: (e: Event) => {
                pwdInput.value = (e.target as HTMLInputElement).value;
              },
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
            s.invalidPassword
              ? h(
                  "div",
                  { style: { color: "#dc2626", fontSize: "12px", marginBottom: "8px" } },
                  "Invalid password. Please try again.",
                )
              : null,
            h(
              "button",
              { type: "submit", style: { ...VUE_PRIMARY_BTN_STYLE, width: "100%", height: "34px" } },
              "Decrypt Locally",
            ),
          ],
        );
      } else if (s.loading) {
        bodyNode = h(
          "div",
          { style: { margin: "auto", color: "#64748b", fontSize: "13px" } },
          "Rendering document in WebAssembly...",
        );
      } else if (s.error) {
        bodyNode = h(
          "div",
          { style: { margin: "auto", color: "#dc2626", fontSize: "13px" } },
          s.error,
        );
      } else if (s.svg) {
        bodyNode = h("div", {
          style: {
            backgroundColor: "#ffffff",
            boxShadow: "0 8px 24px rgba(15, 23, 42, 0.08)",
            borderRadius: "6px",
            transformOrigin: "top center",
            transform: `scale(${s.zoom})`,
            lineHeight: "0",
          },
          innerHTML: s.svg,
        });
      } else {
        bodyNode = h(
          "div",
          { style: { margin: "auto", color: "#94a3b8", fontSize: "13px" } },
          "No document loaded",
        );
      }

      return h(
        "div",
        {
          "data-oxpage-viewer": "",
          style: {
            display: "flex",
            flexDirection: "column",
            border: "1px solid #e2e8f0",
            borderRadius: "12px",
            overflow: "hidden",
            backgroundColor: "#f8fafc",
            fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif",
            color: "#0f172a",
          },
        },
        [
          toolbarNode,
          h(
            "div",
            {
              "data-oxpage-stage": "",
              style: {
                flex: "1",
                overflow: "auto",
                padding: "20px",
                display: "flex",
                justifyContent: "center",
                alignItems: "flex-start",
                minHeight: "360px",
              },
            },
            [bodyNode],
          ),
        ],
      );
    };
  },
});
