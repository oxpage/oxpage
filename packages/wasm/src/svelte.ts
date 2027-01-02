import type { FontSource } from "./index.js";
import {
  OxPageSessionController,
  type OxPageSheetMode,
  type OxPageSource,
  type OxPageStateListener,
  type OxPageViewerOptions,
  type OxPageViewerState,
} from "./viewer-core.js";

export type {
  OxPageSheetMode,
  OxPageSource,
  OxPageViewerOptions,
  OxPageViewerState,
};

/**
 * Standard Svelte 4 & Svelte 5 readable store (`$viewer` auto-subscription) backed by
 * `OxPageSessionController`, with zero external framework runtime dependencies.
 */
export interface OxPageStore {
  /** Standard Svelte store `subscribe` contract (invokes immediately with current state). */
  subscribe: (run: OxPageStateListener) => () => void;
  getState: () => OxPageViewerState;
  open: (
    source: OxPageSource,
    options?: { password?: string; page?: number; sheet?: number; sheetMode?: OxPageSheetMode },
  ) => Promise<void>;
  submitPassword: (password: string) => Promise<void>;
  close: () => Promise<void>;
  goToPage: (pageIndex: number) => Promise<void>;
  nextPage: () => Promise<void>;
  prevPage: () => Promise<void>;
  setSheet: (sheetIndex: number) => Promise<void>;
  setSheetMode: (mode: OxPageSheetMode) => Promise<void>;
  setZoom: (zoom: number) => void;
  loadFont: (source: FontSource) => Promise<number>;
  exportPdf: () => Promise<Uint8Array>;
  exportPng: (pageIndex?: number, dpi?: number) => Promise<Uint8Array>;
  downloadPdf: (filename?: string) => Promise<Uint8Array>;
  downloadPng: (pageIndex?: number, dpi?: number, filename?: string) => Promise<Uint8Array>;
  dispose: () => Promise<void>;
}

/**
 * Create a Svelte-compatible reactive store for `oxpage`.
 * Works seamlessly with `$store` in Svelte 4 and `$effect` / Runes in Svelte 5.
 */
export function createOxPageStore(options: OxPageViewerOptions = {}): OxPageStore {
  const controller = new OxPageSessionController(options);

  return {
    subscribe(run: OxPageStateListener): () => void {
      run(controller.getState());
      return controller.subscribe(run);
    },
    getState: () => controller.getState(),
    async open(source, openOpts) {
      await controller.open(source, openOpts);
    },
    async submitPassword(password) {
      await controller.submitPassword(password);
    },
    close: () => controller.close(),
    goToPage: (idx) => controller.setPage(idx),
    nextPage: () => controller.nextPage(),
    prevPage: () => controller.prevPage(),
    setSheet: (idx) => controller.setSheet(idx),
    setSheetMode: (mode) => controller.setSheetMode(mode),
    setZoom: (zoom) => controller.setZoom(zoom),
    loadFont: (font) => controller.loadFont(font),
    exportPdf: () => controller.exportPdf(),
    exportPng: (pageIndex, dpi = 150) => controller.exportPng(pageIndex, dpi),
    downloadPdf: (filename) => controller.downloadPdf(filename),
    downloadPng: (pageIndex, dpi = 150, filename) => controller.downloadPng(pageIndex, dpi, filename),
    dispose: () => controller.dispose(),
  };
}

export interface OxPageActionParams extends OxPageViewerOptions {
  src?: OxPageSource | null;
  password?: string;
  page?: number;
  zoom?: number;
  onStateChange?: (state: OxPageViewerState) => void;
}

export interface SvelteActionReturn<P> {
  update?: (params: P) => void;
  destroy?: () => void;
}

/**
 * Official Svelte action (`<div use:oxpageViewer={{ src: file, fonts: [...] }} />`) that
 * renders the active page SVG into `node`, updates reactively on prop changes, and disposes
 * WASM heap memory automatically when the element unmounts.
 */
export function oxpageViewer(
  node: HTMLElement,
  params: OxPageActionParams = {},
): SvelteActionReturn<OxPageActionParams> {
  const controller = new OxPageSessionController(params);
  let lastSrc: OxPageSource | null | undefined = undefined;
  let lastPassword: string | undefined = undefined;
  let currentOnStateChange = params.onStateChange;

  const unsubscribe = controller.subscribe((state) => {
    currentOnStateChange?.(state);
    if (state.loading) {
      node.style.transform = "";
      node.textContent = "Rendering document in WebAssembly...";
    } else if (state.error) {
      node.style.transform = "";
      node.textContent = state.error;
    } else if (state.svg) {
      node.style.transformOrigin = "top center";
      node.style.transform = state.zoom !== 1 ? `scale(${state.zoom})` : "";
      node.innerHTML = state.svg;
    } else {
      node.style.transform = "";
      node.innerHTML = "";
    }
  });

  const applyParams = (next: OxPageActionParams) => {
    currentOnStateChange = next.onStateChange;
    if (next.zoom !== undefined) {
      controller.setZoom(next.zoom);
    }
    if (!next.src) {
      if (lastSrc) {
        lastSrc = null;
        lastPassword = undefined;
        void controller.close();
      }
      return;
    }
    if (next.src !== lastSrc || next.password !== lastPassword) {
      lastSrc = next.src;
      lastPassword = next.password;
      void controller.open(next.src, {
        password: next.password,
        page: next.page,
      });
    } else if (next.page !== undefined && controller.getState().pageCount > 0) {
      void controller.setPage(next.page);
    }
  };

  applyParams(params);

  return {
    update(next: OxPageActionParams) {
      applyParams(next);
    },
    destroy() {
      unsubscribe();
      void controller.dispose();
    },
  };
}
