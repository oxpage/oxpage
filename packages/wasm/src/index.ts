import initWasm, {
  OxPageDocument as RawOxPageDocument,
  OxPageEngine as RawOxPageEngine,
  layout_docx_to_json,
  layout_pptx_to_json,
  layout_xlsx_to_json,
  render_docx_first_page_svg,
  render_pptx_slide_svg,
  render_xlsx_page_svg,
  render_xlsx_viewport_svg,
  type InitInput,
} from "../pkg/oxpage_wasm.js";

export type OxPageKind = "docx" | "pptx" | "xlsx";

export interface OxPagePageSummary {
  index: number;
  widthPt: number;
  heightPt: number;
}

export interface OxPageMetadata {
  kind: OxPageKind;
  pageCount: number;
  pages: OxPagePageSummary[];
  sheetNames: string[];
}

export interface SheetViewportOptions {
  scrollX?: number;
  scrollY?: number;
  widthPt: number;
  heightPt: number;
}

export type BinarySource = Uint8Array | ArrayBuffer | Blob;
export type FontSource = BinarySource | string | URL;

export interface CreateOxPageOptions {
  /**
   * Optional URL, `Response`, `WebAssembly.Module`, or raw bytes for `oxpage_wasm_bg.wasm`.
   * When omitted in browsers, `wasm-bindgen` resolves the adjacent `.wasm` asset automatically.
   */
  wasm?: InitInput | Promise<InitInput>;
  /**
   * Optional list of TrueType/OpenType font bytes or URLs to preload into the WASM engine.
   */
  fonts?: FontSource[];
}

let wasmInitPromise: Promise<unknown> | null = null;

async function ensureWasmInitialized(wasm?: InitInput | Promise<InitInput>): Promise<void> {
  if (!wasmInitPromise) {
    wasmInitPromise = (
      wasm !== undefined ? initWasm({ module_or_path: wasm }) : initWasm()
    ).catch((err) => {
      wasmInitPromise = null;
      throw err;
    });
  }
  await wasmInitPromise;
}

async function toBytes(input: BinarySource): Promise<Uint8Array> {
  if (input instanceof Uint8Array) return input;
  if (input instanceof ArrayBuffer) return new Uint8Array(input);
  const buf = await input.arrayBuffer();
  return new Uint8Array(buf);
}

/**
 * Stateful handle to a parsed and laid-out document inside WebAssembly memory.
 * Call {@link dispose} when finished to immediately release WASM heap allocations.
 */
export class OxPageHandle {
  readonly metadata: OxPageMetadata;
  #disposed = false;
  readonly #engine: RawOxPageEngine;
  readonly #doc: RawOxPageDocument;

  constructor(engine: RawOxPageEngine, doc: RawOxPageDocument) {
    this.#engine = engine;
    this.#doc = doc;
    try {
      this.metadata = JSON.parse(doc.metadataJson()) as OxPageMetadata;
    } catch (err) {
      this.#disposed = true;
      doc.free();
      throw err;
    }
  }

  get kind(): OxPageKind {
    return this.metadata.kind;
  }

  get pageCount(): number {
    return this.metadata.pageCount;
  }

  get sheetNames(): readonly string[] {
    return this.metadata.sheetNames;
  }

  get disposed(): boolean {
    return this.#disposed;
  }

  #assertOpen(): void {
    if (this.#disposed) {
      throw new Error("OxPageHandle has already been disposed");
    }
  }

  /** Render a single 0-indexed page or slide as a standalone SVG string (with embedded media). */
  renderPageSvg(pageIndex: number): string {
    this.#assertOpen();
    return this.#doc.renderPageSvg(pageIndex);
  }

  /** Render a single 0-indexed page or slide to PNG bytes at the given DPI (default 150). */
  renderPagePng(pageIndex: number, dpi = 150): Uint8Array {
    this.#assertOpen();
    return this.#doc.renderPagePng(this.#engine, pageIndex, dpi);
  }

  /** Render a virtual-scrolled viewport of a spreadsheet sheet to SVG. */
  renderSheetViewportSvg(sheetIndex: number, viewport: SheetViewportOptions): string {
    this.#assertOpen();
    return this.#doc.renderSheetViewportSvg(
      this.#engine,
      sheetIndex,
      viewport.scrollX ?? 0,
      viewport.scrollY ?? 0,
      viewport.widthPt,
      viewport.heightPt,
    );
  }

  /** Export the entire document as a pure-Rust vector PDF 1.7 byte buffer. */
  exportPdf(): Uint8Array {
    this.#assertOpen();
    return this.#doc.exportPdf(this.#engine);
  }

  /** Release underlying WebAssembly memory for this document. */
  dispose(): void {
    if (!this.#disposed) {
      this.#disposed = true;
      this.#doc.free();
    }
  }

  [Symbol.dispose](): void {
    this.dispose();
  }
}

/**
 * Reusable browser/Node.js Office rendering engine backed by `oxpage-wasm`.
 * Keeps loaded TrueType/OpenType fonts in memory across multiple opened documents.
 */
export class OxPage {
  #disposed = false;
  readonly #engine: RawOxPageEngine;

  constructor(engine: RawOxPageEngine) {
    this.#engine = engine;
  }

  get fontFaceCount(): number {
    this.#assertOpen();
    return this.#engine.fontFaceCount();
  }

  #assertOpen(): void {
    if (this.#disposed) {
      throw new Error("OxPage engine has already been disposed");
    }
  }

  /** Register a TTF/OTF font from bytes, Blob/File, or remote URL. Returns total loaded face count. */
  async loadFont(source: FontSource): Promise<number> {
    this.#assertOpen();
    let bytes: Uint8Array;
    if (typeof source === "string" || source instanceof URL) {
      const res = await fetch(source);
      if (!res.ok) {
        throw new Error(`Failed to fetch font ${String(source)}: HTTP ${res.status}`);
      }
      bytes = new Uint8Array(await res.arrayBuffer());
    } else {
      bytes = await toBytes(source);
    }
    this.#assertOpen();
    return this.#engine.loadFontBytes(bytes);
  }

  /**
   * Parse and lay out any supported document (`.docx`, `.pptx`, `.xlsx`, `.csv`, `.tsv`,
   * `.doc`, `.xls`, `.ppt`, and password-protected OOXML).
   */
  async open(
    filename: string,
    data: BinarySource,
    password?: string,
  ): Promise<OxPageHandle> {
    this.#assertOpen();
    const bytes = await toBytes(data);
    this.#assertOpen();
    const rawDoc = this.#engine.openDocument(filename, bytes, password);
    try {
      return new OxPageHandle(this.#engine, rawDoc);
    } catch (err) {
      throw err;
    }
  }

  /** Convenience helper: open a browser `File` object directly. */
  async openFile(file: File, password?: string): Promise<OxPageHandle> {
    return this.open(file.name, file, password);
  }

  /** Release the underlying WASM engine and all registered font memory. */
  dispose(): void {
    if (!this.#disposed) {
      this.#disposed = true;
      this.#engine.free();
    }
  }

  [Symbol.dispose](): void {
    this.dispose();
  }
}

/** Initialize the `oxpage` WebAssembly module and create a reusable {@link OxPage} engine instance. */
export async function createOxPage(options: CreateOxPageOptions = {}): Promise<OxPage> {
  await ensureWasmInitialized(options.wasm);
  const engine = new OxPage(new RawOxPageEngine());
  try {
    if (options.fonts && options.fonts.length > 0) {
      for (const font of options.fonts) {
        await engine.loadFont(font);
      }
    }
    return engine;
  } catch (err) {
    engine.dispose();
    throw err;
  }
}

export {
  createFontShardLoader,
  FontShardLoader,
  type CreateFontShardLoaderOptions,
  type FontLoadTarget,
  type FontShard,
} from "./font-shards.js";

export {
  createOxPageWorker,
  OxPageWorker,
  OxPageWorkerHandle,
  type CreateOxPageWorkerOptions,
} from "./worker-client.js";

export {
  classifyPasswordError,
  createOxPageEngine,
  downloadOxPageBlob,
  INITIAL_VIEWER_STATE,
  OxPageSessionController,
  resolveOxPageSource,
  type OxPageEngineInitOptions,
  type OxPageEngineLike,
  type OxPageHandleLike,
  type OxPageSheetMode,
  type OxPageSource,
  type OxPageStateListener,
  type OxPageViewerOptions,
  type OxPageViewerState,
} from "./viewer-core.js";

export type { WorkerPortLike } from "./worker-protocol.js";

export {
  RawOxPageDocument,
  RawOxPageEngine,
  initWasm,
  layout_docx_to_json,
  layout_pptx_to_json,
  layout_xlsx_to_json,
  render_docx_first_page_svg,
  render_pptx_slide_svg,
  render_xlsx_page_svg,
  render_xlsx_viewport_svg,
};
