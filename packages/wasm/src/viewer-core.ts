import {
  createOxPage,
  createOxPageWorker,
  type BinarySource,
  type CreateOxPageOptions,
  type CreateOxPageWorkerOptions,
  type FontSource,
  type OxPage,
  type OxPageHandle,
  type OxPageKind,
  type OxPageWorker,
  type OxPageWorkerHandle,
  type SheetViewportOptions,
} from "./index.js";

export type OxPageEngineLike = OxPage | OxPageWorker;
export type OxPageHandleLike = OxPageHandle | OxPageWorkerHandle;
export type OxPageSheetMode = "print" | "viewport";

/**
 * Accepted document input for high-level framework SDKs (`oxpage/react`, `oxpage/vue`,
 * `oxpage/svelte`, `oxpage/element`).
 */
export type OxPageSource =
  | File
  | string
  | URL
  | {
      filename: string;
      data: BinarySource;
    };

export interface OxPageEngineInitOptions extends CreateOxPageOptions {
  /**
   * Run parsing, PNG rasterization, and PDF export off the main UI thread in a Web Worker.
   * Pass `true` to use the default Worker constructor, or a `CreateOxPageWorkerOptions` object
   * (recommended for Vite/Webpack/Next.js bundlers via `new Worker(...)`).
   */
  worker?: boolean | CreateOxPageWorkerOptions;
}

export interface OxPageViewerOptions extends OxPageEngineInitOptions {
  /** Initial 0-indexed page/slide to display when a document opens. Defaults to `0`. */
  initialPage?: number;
  /** Initial 0-indexed spreadsheet tab when opening XLSX/CSV. Defaults to `0`. */
  initialSheet?: number;
  /** Initial spreadsheet display mode (`"print"` or `"viewport"`). Defaults to `"print"`. */
  initialSheetMode?: OxPageSheetMode;
  /** Initial zoom scale (`0.5`..`2.5`). Defaults to `1.0`. */
  initialZoom?: number;
  /** Virtual spreadsheet viewport width in points. Defaults to `920`. */
  viewportWidthPt?: number;
  /** Virtual spreadsheet viewport height in points. Defaults to `520`. */
  viewportHeightPt?: number;
  /** Optional custom engine instance to reuse across multiple viewers (will not be disposed by this session). */
  engine?: OxPageEngineLike | null;
}

export interface OxPageViewerState {
  ready: boolean;
  loading: boolean;
  error: string | null;
  passwordRequired: boolean;
  invalidPassword: boolean;
  filename: string;
  kind: OxPageKind | null;
  pageCount: number;
  currentPage: number;
  sheetNames: readonly string[];
  currentSheet: number;
  sheetMode: OxPageSheetMode;
  zoom: number;
  svg: string;
  openMs: number | null;
  renderMs: number | null;
  fontFaceCount: number;
}

export type OxPageStateListener = (state: OxPageViewerState) => void;

export const INITIAL_VIEWER_STATE: OxPageViewerState = Object.freeze({
  ready: false,
  loading: false,
  error: null,
  passwordRequired: false,
  invalidPassword: false,
  filename: "",
  kind: null,
  pageCount: 0,
  currentPage: 0,
  sheetNames: Object.freeze([]),
  currentSheet: 0,
  sheetMode: "print",
  zoom: 1,
  svg: "",
  openMs: null,
  renderMs: null,
  fontFaceCount: 0,
});

function inferFilenameFromUrl(input: string | URL): string {
  try {
    const raw = typeof input === "string" ? input : input.href;
    const withoutQuery = raw.split(/[?#]/)[0] ?? "";
    const last = withoutQuery.split("/").filter(Boolean).pop();
    if (last && last.includes(".")) {
      return decodeURIComponent(last);
    }
  } catch {
    // fallback below
  }
  return "document.docx";
}

async function binaryToUint8Array(data: BinarySource): Promise<Uint8Array> {
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  return new Uint8Array(await data.arrayBuffer());
}

/** Resolve any `OxPageSource` (`File`, URL string, `URL`, or `{ filename, data }`) to raw bytes. */
export async function resolveOxPageSource(
  source: OxPageSource,
): Promise<{ filename: string; bytes: Uint8Array }> {
  if (typeof File !== "undefined" && source instanceof File) {
    return {
      filename: source.name || "document.docx",
      bytes: new Uint8Array(await source.arrayBuffer()),
    };
  }
  if (typeof source === "string" || source instanceof URL) {
    const res = await fetch(source);
    if (!res.ok) {
      throw new Error(`Failed to fetch ${String(source)}: HTTP ${res.status}`);
    }
    const bytes = new Uint8Array(await res.arrayBuffer());
    return {
      filename: inferFilenameFromUrl(source),
      bytes,
    };
  }
  if (!("data" in source)) {
    return {
      filename: source.name || "document.docx",
      bytes: new Uint8Array(await source.arrayBuffer()),
    };
  }
  return {
    filename: source.filename,
    bytes: await binaryToUint8Array(source.data),
  };
}

/** Detect whether an `oxpage` error indicates an encrypted document requiring or rejecting a password. */
export function classifyPasswordError(err: unknown): { required: boolean; invalid: boolean } {
  const msg = (err instanceof Error ? err.message : String(err)).toLowerCase();
  if (msg.includes("invalid password")) {
    return { required: true, invalid: true };
  }
  if (msg.includes("password required")) {
    return { required: true, invalid: false };
  }
  return { required: false, invalid: false };
}

/** Trigger a browser file download from raw bytes. Safe no-op in non-DOM environments. */
export function downloadOxPageBlob(bytes: Uint8Array, filename: string, mime: string): void {
  if (typeof document === "undefined" || typeof URL === "undefined") return;
  const blob = new Blob([bytes as unknown as BlobPart], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}

/** Initialize either a main-thread `OxPage` or off-main-thread `OxPageWorker` engine. */
export async function createOxPageEngine(
  options: OxPageEngineInitOptions = {},
): Promise<OxPageEngineLike> {
  if (options.worker && typeof Worker !== "undefined") {
    const workerWasm: CreateOxPageWorkerOptions["wasm"] =
      typeof options.wasm === "string" ||
      options.wasm instanceof URL ||
      options.wasm instanceof Uint8Array ||
      options.wasm instanceof ArrayBuffer
        ? options.wasm
        : undefined;
    const workerOpts: CreateOxPageWorkerOptions =
      typeof options.worker === "object"
        ? {
            ...options.worker,
            wasm: options.worker.wasm ?? workerWasm,
            fonts: options.worker.fonts ?? options.fonts,
          }
        : { wasm: workerWasm, fonts: options.fonts };
    try {
      return await createOxPageWorker(workerOpts);
    } catch {
      // Graceful fallback to main-thread WASM if Worker creation is blocked by CSP
    }
  }
  return createOxPage({ wasm: options.wasm, fonts: options.fonts });
}

function nowMs(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

/**
 * Framework-agnostic stateful controller managing WASM engine initialization, document lifecycle,
 * pagination, spreadsheet viewports, zoom, password unlocking, and PDF/PNG export.
 *
 * Powers `oxpage/react`, `oxpage/vue`, `oxpage/svelte`, and `oxpage/element`.
 */
export class OxPageSessionController {
  #options: OxPageViewerOptions;
  #engine: OxPageEngineLike | null = null;
  #ownsEngine = false;
  #initPromise: Promise<OxPageEngineLike> | null = null;
  #doc: OxPageHandleLike | null = null;
  #lastOpened: { filename: string; bytes: Uint8Array; password?: string } | null = null;
  #disposed = false;
  #openSeq = 0;
  #renderSeq = 0;
  #listeners = new Set<OxPageStateListener>();
  #state: OxPageViewerState;

  constructor(options: OxPageViewerOptions = {}) {
    this.#options = options;
    this.#state = {
      ...INITIAL_VIEWER_STATE,
      currentPage: Math.max(0, options.initialPage ?? 0),
      currentSheet: Math.max(0, options.initialSheet ?? 0),
      sheetMode: options.initialSheetMode ?? "print",
      zoom: clampZoom(options.initialZoom ?? 1),
    };
    if (options.engine) {
      this.#engine = options.engine;
      this.#ownsEngine = false;
      this.#state = {
        ...this.#state,
        ready: true,
        fontFaceCount: options.engine.fontFaceCount,
      };
    }
  }

  getState(): OxPageViewerState {
    return this.#state;
  }

  get engine(): OxPageEngineLike | null {
    return this.#engine;
  }

  get handle(): OxPageHandleLike | null {
    return this.#doc;
  }

  subscribe(listener: OxPageStateListener): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  #setState(patch: Partial<OxPageViewerState>): void {
    if (this.#disposed) return;
    this.#state = { ...this.#state, ...patch };
    for (const listener of this.#listeners) {
      listener(this.#state);
    }
  }

  /** Lazily initialize (or reuse) the underlying WASM engine. Safe to call repeatedly. */
  async ensureEngine(): Promise<OxPageEngineLike> {
    if (this.#disposed) {
      throw new Error("OxPageSessionController has been disposed");
    }
    if (this.#engine) return this.#engine;
    if (!this.#initPromise) {
      this.#initPromise = (async () => {
        const instance = await createOxPageEngine(this.#options);
        if (this.#disposed) {
          await instance.dispose();
          throw new Error("OxPageSessionController disposed during initialization");
        }
        this.#engine = instance;
        this.#ownsEngine = true;
        this.#setState({
          ready: true,
          fontFaceCount: instance.fontFaceCount,
        });
        return instance;
      })().catch((err) => {
        this.#initPromise = null;
        if (!this.#disposed) {
          this.#setState({
            loading: false,
            error: err instanceof Error ? err.message : String(err),
          });
        }
        throw err;
      });
    }
    return this.#initPromise;
  }

  /** Open and render any supported Office/spreadsheet/legacy document. */
  async open(
    source: OxPageSource,
    options: { password?: string; page?: number; sheet?: number; sheetMode?: OxPageSheetMode } = {},
  ): Promise<OxPageHandleLike | null> {
    const seq = ++this.#openSeq;
    ++this.#renderSeq;
    this.#setState({
      loading: true,
      error: null,
      passwordRequired: false,
      invalidPassword: false,
      kind: null,
      pageCount: 0,
      currentPage: 0,
      sheetNames: [],
      currentSheet: 0,
      svg: "",
      openMs: null,
      renderMs: null,
    });

    try {
      const [engine, resolved] = await Promise.all([
        this.ensureEngine(),
        resolveOxPageSource(source),
      ]);
      if (this.#disposed || seq !== this.#openSeq) return null;

      await this.#disposeCurrentDoc();
      if (this.#disposed || seq !== this.#openSeq) return null;

      this.#lastOpened = {
        filename: resolved.filename,
        bytes: resolved.bytes,
        password: options.password,
      };

      const t0 = nowMs();
      const doc = await engine.open(resolved.filename, resolved.bytes, options.password);
      const openMs = Number((nowMs() - t0).toFixed(1));

      if (this.#disposed || seq !== this.#openSeq) {
        await doc.dispose();
        return null;
      }

      this.#doc = doc;
      const targetPage = clampIndex(options.page ?? this.#options.initialPage ?? 0, doc.pageCount);
      const targetSheet = clampIndex(
        options.sheet ?? this.#options.initialSheet ?? 0,
        doc.sheetNames.length,
      );
      const mode = options.sheetMode ?? this.#options.initialSheetMode ?? "print";

      this.#setState({
        ready: true,
        filename: resolved.filename,
        kind: doc.kind,
        pageCount: doc.pageCount,
        currentPage: targetPage,
        sheetNames: [...doc.sheetNames],
        currentSheet: targetSheet,
        sheetMode: mode,
        openMs,
        fontFaceCount: engine.fontFaceCount,
      });

      await this.#renderActive(doc, targetPage, targetSheet, mode);
      return doc;
    } catch (err) {
      if (this.#disposed || seq !== this.#openSeq) return null;
      const pwd = classifyPasswordError(err);
      if (pwd.required) {
        this.#setState({
          loading: false,
          error: null,
          passwordRequired: true,
          invalidPassword: pwd.invalid || Boolean(options.password),
          filename: this.#lastOpened?.filename ?? this.#state.filename,
          kind: null,
          pageCount: 0,
          currentPage: 0,
          sheetNames: [],
          currentSheet: 0,
          svg: "",
          openMs: null,
          renderMs: null,
        });
        return null;
      }
      this.#lastOpened = null;
      this.#setState({
        loading: false,
        error: err instanceof Error ? err.message : String(err),
        passwordRequired: false,
        invalidPassword: false,
        kind: null,
        pageCount: 0,
        currentPage: 0,
        sheetNames: [],
        currentSheet: 0,
        svg: "",
        openMs: null,
        renderMs: null,
      });
      return null;
    }
  }

  /** Close the active document, free its WASM handle, and reset viewer presentation state. */
  async close(): Promise<void> {
    ++this.#openSeq;
    ++this.#renderSeq;
    this.#lastOpened = null;
    await this.#disposeCurrentDoc();
    this.#setState({
      loading: false,
      error: null,
      passwordRequired: false,
      invalidPassword: false,
      filename: "",
      kind: null,
      pageCount: 0,
      currentPage: 0,
      sheetNames: [],
      currentSheet: 0,
      sheetMode: this.#options.initialSheetMode ?? "print",
      svg: "",
      openMs: null,
      renderMs: null,
    });
  }

  /** Retry opening the most recent encrypted document with a user-supplied password. */
  async submitPassword(password: string): Promise<OxPageHandleLike | null> {
    if (!this.#lastOpened) return null;
    return this.open(
      { filename: this.#lastOpened.filename, data: this.#lastOpened.bytes },
      { password },
    );
  }

  /** Navigate to a 0-indexed page or slide. */
  async setPage(pageIndex: number): Promise<void> {
    const doc = this.#doc;
    if (!doc || this.#disposed) return;
    const next = clampIndex(pageIndex, doc.pageCount);
    const mode = doc.kind === "xlsx" ? "print" : this.#state.sheetMode;
    await this.#renderActive(doc, next, this.#state.currentSheet, mode);
  }

  async nextPage(): Promise<void> {
    if (this.#state.currentPage + 1 < this.#state.pageCount) {
      await this.setPage(this.#state.currentPage + 1);
    }
  }

  async prevPage(): Promise<void> {
    if (this.#state.currentPage > 0) {
      await this.setPage(this.#state.currentPage - 1);
    }
  }

  /** Switch the active spreadsheet sheet (enters virtual viewport mode automatically). */
  async setSheet(sheetIndex: number): Promise<void> {
    const doc = this.#doc;
    if (!doc || this.#disposed) return;
    const next = clampIndex(sheetIndex, doc.sheetNames.length);
    await this.#renderActive(doc, this.#state.currentPage, next, "viewport");
  }

  /** Switch spreadsheet rendering between paginated print layout and virtual viewport. */
  async setSheetMode(mode: OxPageSheetMode): Promise<void> {
    const doc = this.#doc;
    if (!doc || this.#disposed) return;
    await this.#renderActive(doc, this.#state.currentPage, this.#state.currentSheet, mode);
  }

  /** Update the visual zoom scale (`0.5`..`2.5`). */
  setZoom(zoom: number): void {
    this.#setState({ zoom: clampZoom(zoom) });
  }

  /** Load an additional TrueType/OpenType font into the engine and re-layout the active document. */
  async loadFont(source: FontSource): Promise<number> {
    const engine = await this.ensureEngine();
    const count = await engine.loadFont(source);
    if (this.#disposed) return count;
    this.#setState({ fontFaceCount: count });
    if (this.#lastOpened && this.#doc) {
      const { filename, bytes, password } = this.#lastOpened;
      await this.open(
        { filename, data: bytes },
        {
          password,
          page: this.#state.currentPage,
          sheet: this.#state.currentSheet,
          sheetMode: this.#state.sheetMode,
        },
      );
    }
    return count;
  }

  /** Export the currently open document as pure-Rust vector PDF 1.7 bytes. */
  async exportPdf(): Promise<Uint8Array> {
    if (!this.#doc) {
      throw new Error("No document is currently open");
    }
    return this.#doc.exportPdf();
  }

  /** Render a single 0-indexed page (defaults to current page) to PNG bytes. */
  async exportPng(pageIndex?: number, dpi = 150): Promise<Uint8Array> {
    if (!this.#doc) {
      throw new Error("No document is currently open");
    }
    const idx = clampIndex(pageIndex ?? this.#state.currentPage, this.#doc.pageCount);
    return this.#doc.renderPagePng(idx, dpi);
  }

  /** Export and trigger a browser download of the vector PDF 1.7 file. */
  async downloadPdf(filename?: string): Promise<Uint8Array> {
    const bytes = await this.exportPdf();
    const outName = filename ?? `${this.#state.filename || "document"}.pdf`;
    downloadOxPageBlob(bytes, outName, "application/pdf");
    return bytes;
  }

  /** Export and trigger a browser download of a page PNG. */
  async downloadPng(pageIndex?: number, dpi = 150, filename?: string): Promise<Uint8Array> {
    const idx = clampIndex(pageIndex ?? this.#state.currentPage, Math.max(1, this.#state.pageCount));
    const bytes = await this.exportPng(idx, dpi);
    const outName = filename ?? `${this.#state.filename || "document"}.page-${idx + 1}.png`;
    downloadOxPageBlob(bytes, outName, "image/png");
    return bytes;
  }

  /** Render the active page/viewport SVG directly and commit page/sheet/svg atomically. */
  async #renderActive(
    doc: OxPageHandleLike,
    pageIdx: number,
    sheetIdx: number,
    mode: OxPageSheetMode,
  ): Promise<void> {
    const seq = ++this.#renderSeq;
    const t0 = nowMs();
    const viewport: SheetViewportOptions = {
      scrollX: 0,
      scrollY: 0,
      widthPt: this.#options.viewportWidthPt ?? 920,
      heightPt: this.#options.viewportHeightPt ?? 520,
    };
    try {
      const svg =
        doc.kind === "xlsx" && mode === "viewport"
          ? await doc.renderSheetViewportSvg(sheetIdx, viewport)
          : await doc.renderPageSvg(pageIdx);
      if (this.#disposed || seq !== this.#renderSeq || this.#doc !== doc) return;
      const renderMs = Number((nowMs() - t0).toFixed(1));
      this.#setState({
        loading: false,
        error: null,
        currentPage: pageIdx,
        currentSheet: sheetIdx,
        sheetMode: mode,
        svg,
        renderMs,
      });
    } catch (err) {
      if (this.#disposed || seq !== this.#renderSeq || this.#doc !== doc) return;
      this.#setState({
        loading: false,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  }

  async #disposeCurrentDoc(): Promise<void> {
    if (this.#doc) {
      const prev = this.#doc;
      this.#doc = null;
      await prev.dispose();
    }
  }

  /** Immediately release the active document handle, cached document bytes/password, and owned engine. */
  async dispose(): Promise<void> {
    if (this.#disposed) return;
    this.#disposed = true;
    ++this.#openSeq;
    ++this.#renderSeq;
    this.#lastOpened = null;
    this.#listeners.clear();
    await this.#disposeCurrentDoc();
    if (this.#engine && this.#ownsEngine) {
      const eng = this.#engine;
      this.#engine = null;
      await eng.dispose();
    } else {
      this.#engine = null;
    }
  }
}

function clampIndex(idx: number, count: number): number {
  if (count <= 0) return 0;
  return Math.min(Math.max(0, Math.floor(idx)), count - 1);
}

function clampZoom(z: number): number {
  if (!Number.isFinite(z)) return 1;
  return Number(Math.min(2.5, Math.max(0.5, z)).toFixed(2));
}
