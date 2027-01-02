import type {
  BinarySource,
  FontSource,
  OxPageKind,
  OxPageMetadata,
  SheetViewportOptions,
} from "./index.js";
import type {
  WorkerFontPayload,
  WorkerPortLike,
  WorkerRequestMessage,
  WorkerRequestPayload,
  WorkerResponseMessage,
  WorkerSuccessData,
} from "./worker-protocol.js";

export interface CreateOxPageWorkerOptions {
  /**
   * Optional pre-created `Worker` or `MessagePort` (useful for custom bundler setups or tests).
   * When omitted in browsers, `oxpage` spawns a module Worker pointing at `./worker-entry.js`.
   */
  worker?: WorkerPortLike;
  /** Optional custom Worker script URL (defaults to `new URL("./worker-entry.js", import.meta.url)`). */
  workerUrl?: string | URL;
  /** Optional `.wasm` URL or raw `Uint8Array` bytes forwarded to the worker. */
  wasm?: Uint8Array | ArrayBuffer | string | URL;
  /** Optional fonts (URLs, `Blob`/`File`, or raw bytes) to preload inside the worker. */
  fonts?: FontSource[];
  /** Timeout in milliseconds for worker initialization handshake (default `15000`). */
  initTimeoutMs?: number;
}

async function toOwnedUint8Array(input: BinarySource): Promise<Uint8Array> {
  if (input instanceof Uint8Array) {
    // Copy if backed by a larger shared buffer so transferring never detaches caller's slice.
    return input.byteOffset === 0 && input.byteLength === input.buffer.byteLength
      ? new Uint8Array(input)
      : input.slice();
  }
  if (input instanceof ArrayBuffer) {
    return new Uint8Array(input.slice(0));
  }
  return new Uint8Array(await input.arrayBuffer());
}

async function serializeFont(source: FontSource): Promise<WorkerFontPayload> {
  if (typeof source === "string") {
    return { kind: "url", url: source };
  }
  if (source instanceof URL) {
    return { kind: "url", url: source.href };
  }
  return { kind: "bytes", bytes: await toOwnedUint8Array(source) };
}

function collectTransfers(payload: WorkerRequestPayload): Transferable[] {
  const out: Transferable[] = [];
  const pushBytes = (bytes?: Uint8Array) => {
    if (
      bytes &&
      bytes.buffer instanceof ArrayBuffer &&
      bytes.byteOffset === 0 &&
      bytes.byteLength === bytes.buffer.byteLength
    ) {
      out.push(bytes.buffer);
    }
  };
  if (payload.type === "init") {
    if (payload.wasm instanceof Uint8Array) pushBytes(payload.wasm);
    if (payload.fonts) {
      for (const f of payload.fonts) {
        if (f.kind === "bytes") pushBytes(f.bytes);
      }
    }
  } else if (payload.type === "loadFont") {
    if (payload.font.kind === "bytes") pushBytes(payload.font.bytes);
  } else if (payload.type === "open") {
    pushBytes(payload.bytes);
  }
  return out;
}

/**
 * Off-main-thread document handle backed by {@link OxPageWorker}.
 * All heavy parsing, SVG/PNG rasterization, and vector PDF export run inside the Web Worker.
 */
export class OxPageWorkerHandle {
  readonly metadata: OxPageMetadata;
  #disposed = false;
  readonly #docId: number;
  readonly #client: OxPageWorker;

  constructor(client: OxPageWorker, docId: number, metadata: OxPageMetadata) {
    this.#client = client;
    this.#docId = docId;
    this.metadata = metadata;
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
      throw new Error("OxPageWorkerHandle has already been disposed");
    }
  }

  /** Render a 0-indexed page or slide to standalone SVG off the main thread. */
  async renderPageSvg(pageIndex: number): Promise<string> {
    this.#assertOpen();
    const res = await this.#client._request({
      type: "renderPageSvg",
      docId: this.#docId,
      pageIndex,
    });
    if (res.type !== "renderPageSvg") throw new Error("Unexpected worker response");
    return res.svg;
  }

  /** Render a 0-indexed page or slide to PNG bytes off the main thread (zero-copy transferred). */
  async renderPagePng(pageIndex: number, dpi = 150): Promise<Uint8Array> {
    this.#assertOpen();
    const res = await this.#client._request({
      type: "renderPagePng",
      docId: this.#docId,
      pageIndex,
      dpi,
    });
    if (res.type !== "renderPagePng") throw new Error("Unexpected worker response");
    return res.bytes;
  }

  /** Render a virtual-scrolled spreadsheet viewport SVG off the main thread. */
  async renderSheetViewportSvg(
    sheetIndex: number,
    viewport: SheetViewportOptions,
  ): Promise<string> {
    this.#assertOpen();
    const res = await this.#client._request({
      type: "renderSheetViewportSvg",
      docId: this.#docId,
      sheetIndex,
      viewport,
    });
    if (res.type !== "renderSheetViewportSvg") throw new Error("Unexpected worker response");
    return res.svg;
  }

  /** Export the entire document as a subsetted vector PDF 1.7 off the main thread. */
  async exportPdf(): Promise<Uint8Array> {
    this.#assertOpen();
    const res = await this.#client._request({
      type: "exportPdf",
      docId: this.#docId,
    });
    if (res.type !== "exportPdf") throw new Error("Unexpected worker response");
    return res.bytes;
  }

  /** Release WASM memory for this document inside the worker. */
  async dispose(): Promise<void> {
    if (!this.#disposed) {
      this.#disposed = true;
      await this.#client._request({ type: "disposeDoc", docId: this.#docId });
    }
  }
}

/**
 * Off-main-thread Web Worker client for `oxpage`, keeping browser UI animations at 60fps
 * even when parsing or exporting multi-hundred-page DOCX/PPTX/XLSX documents.
 */
export class OxPageWorker {
  #disposed = false;
  #deadError: Error | null = null;
  #nextId = 1;
  #fontFaceCount = 0;
  readonly #port: WorkerPortLike;
  readonly #ownsWorker: boolean;
  readonly #pending = new Map<
    number,
    { resolve: (data: WorkerSuccessData) => void; reject: (err: Error) => void }
  >();
  readonly #onMessage: (event: MessageEvent<unknown>) => void;
  readonly #onError: (event: Event) => void;
  readonly #onMessageError: (event: Event) => void;

  constructor(port: WorkerPortLike, ownsWorker: boolean) {
    this.#port = port;
    this.#ownsWorker = ownsWorker;
    this.#onMessage = (event: MessageEvent<unknown>) => {
      const msg = event.data as WorkerResponseMessage | undefined;
      if (!msg || typeof msg.id !== "number") return;
      const entry = this.#pending.get(msg.id);
      if (!entry) return;
      this.#pending.delete(msg.id);
      if (msg.ok) {
        entry.resolve(msg.data);
      } else {
        entry.reject(new Error(msg.error));
      }
    };
    const failAll = (err: Error) => {
      this.#deadError = err;
      for (const entry of this.#pending.values()) {
        entry.reject(err);
      }
      this.#pending.clear();
    };
    this.#onError = (event: Event) => {
      const message =
        "message" in event && typeof (event as ErrorEvent).message === "string" && (event as ErrorEvent).message
          ? (event as ErrorEvent).message
          : "OxPage worker encountered an uncaught error";
      failAll(new Error(message));
    };
    this.#onMessageError = () => {
      failAll(new Error("OxPage worker failed to deserialize a message"));
    };
    this.#port.addEventListener("message", this.#onMessage);
    this.#port.addEventListener("error", this.#onError);
    this.#port.addEventListener("messageerror", this.#onMessageError);
    this.#port.start?.();
  }

  get fontFaceCount(): number {
    return this.#fontFaceCount;
  }

  get disposed(): boolean {
    return this.#disposed;
  }

  /** @internal */
  _request(payload: WorkerRequestPayload, timeoutMs?: number): Promise<WorkerSuccessData> {
    if (this.#disposed) {
      return Promise.reject(new Error("OxPageWorker has already been disposed"));
    }
    if (this.#deadError) {
      return Promise.reject(this.#deadError);
    }
    const id = this.#nextId++;
    return new Promise<WorkerSuccessData>((resolve, reject) => {
      let timer: ReturnType<typeof setTimeout> | null = null;
      const clearTimer = () => {
        if (timer !== null) {
          clearTimeout(timer);
          timer = null;
        }
      };
      this.#pending.set(id, {
        resolve: (data) => {
          clearTimer();
          resolve(data);
        },
        reject: (err) => {
          clearTimer();
          reject(err);
        },
      });
      if (timeoutMs !== undefined && timeoutMs > 0) {
        timer = setTimeout(() => {
          const entry = this.#pending.get(id);
          if (entry) {
            this.#pending.delete(id);
            const err = new Error(`OxPageWorker request "${payload.type}" timed out after ${timeoutMs}ms`);
            entry.reject(err);
          }
        }, timeoutMs);
      }
      const msg: WorkerRequestMessage = { id, payload };
      try {
        this.#port.postMessage(msg, collectTransfers(payload));
      } catch (err) {
        this.#pending.delete(id);
        clearTimer();
        reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  }

  /** @internal */
  async _init(options: CreateOxPageWorkerOptions): Promise<void> {
    let wasmPayload: Uint8Array | string | undefined;
    if (typeof options.wasm === "string") {
      wasmPayload = options.wasm;
    } else if (options.wasm instanceof URL) {
      wasmPayload = options.wasm.href;
    } else if (options.wasm instanceof Uint8Array || options.wasm instanceof ArrayBuffer) {
      wasmPayload = await toOwnedUint8Array(options.wasm);
    }
    const fontPayloads = options.fonts
      ? await Promise.all(options.fonts.map(serializeFont))
      : undefined;
    const timeoutMs = options.initTimeoutMs ?? 15_000;
    try {
      const res = await this._request(
        {
          type: "init",
          wasm: wasmPayload,
          fonts: fontPayloads,
        },
        timeoutMs,
      );
      if (res.type === "init") {
        this.#fontFaceCount = res.fontFaceCount;
      }
    } catch (err) {
      this.#deadError = err instanceof Error ? err : new Error(String(err));
      throw err;
    }
  }

  /** Load a TrueType/OpenType font into the worker engine. */
  async loadFont(source: FontSource): Promise<number> {
    const font = await serializeFont(source);
    const res = await this._request({ type: "loadFont", font });
    if (res.type !== "loadFont") throw new Error("Unexpected worker response");
    this.#fontFaceCount = res.fontFaceCount;
    return res.fontFaceCount;
  }

  /** Parse and lay out a document inside the Web Worker. */
  async open(
    filename: string,
    data: BinarySource,
    password?: string,
  ): Promise<OxPageWorkerHandle> {
    const bytes = await toOwnedUint8Array(data);
    const res = await this._request({ type: "open", filename, bytes, password });
    if (res.type !== "open") throw new Error("Unexpected worker response");
    return new OxPageWorkerHandle(this, res.docId, res.metadata);
  }

  /** Convenience helper: open a browser `File` off the main thread. */
  async openFile(file: File, password?: string): Promise<OxPageWorkerHandle> {
    return this.open(file.name, file, password);
  }

  /** Dispose the worker's WASM engine and terminate/close the worker port. */
  async dispose(): Promise<void> {
    if (this.#disposed) return;
    if (!this.#deadError) {
      try {
        await this._request({ type: "disposeEngine" }, 1_000);
      } catch {
        // ignore errors or timeout if worker already closed/hung
      }
    }
    this.#disposed = true;
    this.#port.removeEventListener("message", this.#onMessage);
    this.#port.removeEventListener("error", this.#onError);
    this.#port.removeEventListener("messageerror", this.#onMessageError);
    if (this.#ownsWorker) {
      this.#port.terminate?.();
    } else {
      this.#port.close?.();
    }
    for (const entry of this.#pending.values()) {
      entry.reject(new Error("OxPageWorker disposed"));
    }
    this.#pending.clear();
  }
}

/**
 * Initialize `oxpage` inside a dedicated Web Worker (or custom `MessagePort`) so heavy
 * parsing, PNG rasterization, and vector PDF export never block the browser main thread.
 */
export async function createOxPageWorker(
  options: CreateOxPageWorkerOptions = {},
): Promise<OxPageWorker> {
  let port: WorkerPortLike;
  let ownsWorker = false;
  if (options.worker) {
    port = options.worker;
  } else {
    if (typeof Worker === "undefined") {
      throw new Error(
        "Global Web Worker API is unavailable; pass a custom `worker` port in non-browser runtimes.",
      );
    }
    // Keep the static `new Worker(new URL("./worker-entry.js", import.meta.url), { type: "module" })`
    // form intact so Vite/Webpack/Rollup statically detect and bundle the worker graph.
    port =
      options.workerUrl !== undefined
        ? (new Worker(options.workerUrl, { type: "module" }) as unknown as WorkerPortLike)
        : (new Worker(new URL("./worker-entry.js", import.meta.url), {
            type: "module",
          }) as unknown as WorkerPortLike);
    ownsWorker = true;
  }

  const client = new OxPageWorker(port, ownsWorker);
  try {
    await client._init(options);
    return client;
  } catch (err) {
    await client.dispose();
    throw err;
  }
}
