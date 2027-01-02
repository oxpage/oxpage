import type { FontSource } from "./index.js";
import {
  OxPageSessionController,
  type OxPageSheetMode,
  type OxPageSource,
  type OxPageViewerOptions,
  type OxPageViewerState,
} from "./viewer-core.js";

export type {
  OxPageSheetMode,
  OxPageSource,
  OxPageViewerOptions,
  OxPageViewerState,
};

const SHADOW_STYLES = `
:host {
  display: block;
  font-family: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  color: #0f172a;
}
.ox-root {
  display: flex;
  flex-direction: column;
  border: 1px solid #e2e8f0;
  border-radius: 12px;
  overflow: hidden;
  background: #f8fafc;
  height: 100%;
}
.ox-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 12px;
  background: #ffffff;
  border-bottom: 1px solid #e2e8f0;
  font-size: 13px;
}
.ox-group {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}
.ox-btn {
  height: 30px;
  padding: 0 10px;
  border-radius: 6px;
  border: 1px solid #cbd5e1;
  background: #ffffff;
  color: #0f172a;
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}
.ox-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.ox-btn.primary {
  border-color: #2563eb;
  background: #2563eb;
  color: #ffffff;
  font-weight: 600;
}
.ox-stage {
  flex: 1;
  overflow: auto;
  padding: 20px;
  display: flex;
  justify-content: center;
  align-items: flex-start;
  min-height: 360px;
}
.ox-page {
  background: #ffffff;
  box-shadow: 0 8px 24px rgba(15, 23, 42, 0.08);
  border-radius: 6px;
  transform-origin: top center;
  line-height: 0;
}
.ox-page svg {
  display: block;
  max-width: 100%;
  height: auto;
}
.ox-status {
  margin: auto;
  font-size: 13px;
  color: #64748b;
}
.ox-error {
  margin: auto;
  font-size: 13px;
  color: #dc2626;
}
.ox-pwd {
  margin: auto;
  max-width: 360px;
  width: 100%;
  padding: 20px;
  border-radius: 12px;
  background: #ffffff;
  border: 1px solid #e2e8f0;
}
.ox-pwd input {
  width: 100%;
  box-sizing: border-box;
  height: 34px;
  padding: 0 10px;
  border: 1px solid #cbd5e1;
  border-radius: 8px;
  margin: 10px 0;
}
`;

const BaseElement: typeof HTMLElement =
  typeof HTMLElement !== "undefined"
    ? HTMLElement
    : (class {} as unknown as typeof HTMLElement);

/**
 * Standard zero-dependency Custom Element (`<oxpage-viewer>`) with Shadow DOM encapsulation.
 * Works natively in Angular, Solid, Qwik, Astro, HTMX, WordPress, and plain HTML.
 */
export class OxPageViewerElement extends BaseElement {
  static observedAttributes = ["src", "page", "zoom", "toolbar", "fonts", "password"];

  #controller: OxPageSessionController | null = null;
  #unsubscribe: (() => void) | null = null;
  #source: OxPageSource | null = null;
  #loadedFontUrls = new Set<string>();
  #lastLoadedSig = "";
  #shadow: ShadowRoot | null = null;

  get state(): OxPageViewerState | null {
    return this.#controller?.getState() ?? null;
  }

  get source(): OxPageSource | null {
    return this.#source;
  }

  set source(val: OxPageSource | null) {
    this.#source = val;
    if (!this.#controller) return;
    if (val) {
      void this.#controller.open(val, {
        password: this.getAttribute("password") ?? undefined,
        page: this.#parseAttrInt("page"),
      });
    } else {
      void this.#controller.close();
    }
  }

  get page(): number {
    return this.#controller?.getState().currentPage ?? 0;
  }

  set page(idx: number) {
    void this.#controller?.setPage(idx);
  }

  get zoom(): number {
    return this.#controller?.getState().zoom ?? 1;
  }

  set zoom(val: number) {
    this.#controller?.setZoom(val);
  }

  connectedCallback(): void {
    if (!this.#shadow && typeof this.attachShadow === "function") {
      this.#shadow = this.attachShadow({ mode: "open" });
    }
    const fontsAttr = this.getAttribute("fonts");
    const fonts = fontsAttr
      ? fontsAttr
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean)
      : undefined;
    this.#loadedFontUrls.clear();
    if (fonts) {
      for (const f of fonts) this.#loadedFontUrls.add(f);
    }

    this.#controller = new OxPageSessionController({
      fonts,
      initialPage: this.#parseAttrInt("page"),
      initialZoom: this.#parseAttrFloat("zoom"),
    });
    this.#unsubscribe = this.#controller.subscribe((st) => this.#render(st));
    this.#render(this.#controller.getState());

    const src = this.#source ?? this.getAttribute("src");
    if (src) {
      void this.#controller.open(src, {
        password: this.getAttribute("password") ?? undefined,
        page: this.#parseAttrInt("page"),
      });
    }
  }

  disconnectedCallback(): void {
    this.#unsubscribe?.();
    this.#unsubscribe = null;
    void this.#controller?.dispose();
    this.#controller = null;
  }

  attributeChangedCallback(name: string, oldValue: string | null, newValue: string | null): void {
    if (oldValue === newValue || !this.#controller) return;
    if (name === "src") {
      if (newValue) {
        this.#source = newValue;
        void this.#controller.open(newValue, {
          password: this.getAttribute("password") ?? undefined,
          page: this.#parseAttrInt("page"),
        });
      } else {
        this.#source = null;
        void this.#controller.close();
      }
    } else if (name === "password") {
      const activeSrc = this.#source ?? this.getAttribute("src");
      if (activeSrc) {
        void this.#controller.open(activeSrc, {
          password: newValue ?? undefined,
          page: this.#parseAttrInt("page"),
        });
      }
    } else if (name === "fonts" && newValue) {
      const nextFonts = newValue
        .split(",")
        .map((s) => s.trim())
        .filter((s) => s && !this.#loadedFontUrls.has(s));
      for (const f of nextFonts) {
        this.#loadedFontUrls.add(f);
        void this.#controller.loadFont(f);
      }
    } else if (name === "page" && newValue !== null) {
      const idx = Number.parseInt(newValue, 10);
      if (!Number.isNaN(idx)) void this.#controller.setPage(idx);
    } else if (name === "zoom" && newValue !== null) {
      const z = Number.parseFloat(newValue);
      if (!Number.isNaN(z)) this.#controller.setZoom(z);
    } else if (name === "toolbar") {
      this.#render(this.#controller.getState());
    }
  }

  async close(): Promise<void> {
    this.#source = null;
    await this.#controller?.close();
  }

  async loadFont(source: FontSource): Promise<number> {
    if (!this.#controller) throw new Error("<oxpage-viewer> is not connected");
    return this.#controller.loadFont(source);
  }

  async exportPdf(): Promise<Uint8Array> {
    if (!this.#controller) throw new Error("<oxpage-viewer> is not connected");
    return this.#controller.exportPdf();
  }

  async exportPng(pageIndex?: number, dpi = 150): Promise<Uint8Array> {
    if (!this.#controller) throw new Error("<oxpage-viewer> is not connected");
    return this.#controller.exportPng(pageIndex, dpi);
  }

  async downloadPdf(filename?: string): Promise<Uint8Array> {
    if (!this.#controller) throw new Error("<oxpage-viewer> is not connected");
    return this.#controller.downloadPdf(filename);
  }

  #parseAttrInt(name: string): number | undefined {
    const raw = this.getAttribute(name);
    if (raw === null) return undefined;
    const parsed = Number.parseInt(raw, 10);
    return Number.isNaN(parsed) ? undefined : parsed;
  }

  #parseAttrFloat(name: string): number | undefined {
    const raw = this.getAttribute(name);
    if (raw === null) return undefined;
    const parsed = Number.parseFloat(raw);
    return Number.isNaN(parsed) ? undefined : parsed;
  }

  #showToolbar(): boolean {
    const attr = this.getAttribute("toolbar");
    return attr === null || (attr !== "false" && attr !== "0");
  }

  #emit(name: string, detail: unknown): void {
    if (typeof CustomEvent === "undefined") return;
    this.dispatchEvent(new CustomEvent(name, { detail, bubbles: true, composed: true }));
  }

  #render(s: OxPageViewerState): void {
    if (s.kind && s.pageCount > 0 && !s.loading) {
      const sig = `${s.filename}:${s.kind}:${s.pageCount}:${s.openMs ?? ""}`;
      if (sig !== this.#lastLoadedSig) {
        this.#lastLoadedSig = sig;
        this.#emit("oxpage-loaded", {
          filename: s.filename,
          kind: s.kind,
          pageCount: s.pageCount,
          sheetNames: s.sheetNames,
        });
      }
    }
    if (s.error) {
      this.#emit("oxpage-error", { message: s.error });
    }
    if (s.passwordRequired) {
      this.#emit("oxpage-password-required", {
        filename: s.filename,
        invalidAttempt: s.invalidPassword,
      });
    }

    const root = this.#shadow;
    if (!root || typeof document === "undefined") return;

    const hasDoc = s.pageCount > 0 && !s.loading && !s.error && !s.passwordRequired;
    const isViewport = s.kind === "xlsx" && s.sheetMode === "viewport";

    root.innerHTML = "";
    const styleEl = document.createElement("style");
    styleEl.textContent = SHADOW_STYLES;
    root.appendChild(styleEl);

    const wrap = document.createElement("div");
    wrap.className = "ox-root";

    if (this.#showToolbar()) {
      const bar = document.createElement("div");
      bar.className = "ox-bar";

      const left = document.createElement("div");
      left.className = "ox-group";

      const prevBtn = document.createElement("button");
      prevBtn.type = "button";
      prevBtn.className = "ox-btn";
      prevBtn.textContent = "Prev";
      prevBtn.disabled = !hasDoc || isViewport || s.currentPage <= 0;
      prevBtn.onclick = () => {
        const next = Math.max(0, s.currentPage - 1);
        void this.#controller?.setPage(next);
        this.#emit("oxpage-page-change", { page: next });
      };

      const label = document.createElement("span");
      label.textContent = hasDoc
        ? isViewport
          ? `Sheet ${s.currentSheet + 1}`
          : `${s.currentPage + 1} / ${s.pageCount}`
        : "—";

      const nextBtn = document.createElement("button");
      nextBtn.type = "button";
      nextBtn.className = "ox-btn";
      nextBtn.textContent = "Next";
      nextBtn.disabled = !hasDoc || isViewport || s.currentPage + 1 >= s.pageCount;
      nextBtn.onclick = () => {
        const next = Math.min(s.pageCount - 1, s.currentPage + 1);
        void this.#controller?.setPage(next);
        this.#emit("oxpage-page-change", { page: next });
      };

      left.append(prevBtn, label, nextBtn);

      const right = document.createElement("div");
      right.className = "ox-group";

      const zOut = document.createElement("button");
      zOut.type = "button";
      zOut.className = "ox-btn";
      zOut.textContent = "−";
      zOut.disabled = !hasDoc || s.zoom <= 0.5;
      zOut.onclick = () => this.#controller?.setZoom(s.zoom - 0.15);

      const zLabel = document.createElement("span");
      zLabel.textContent = `${Math.round(s.zoom * 100)}%`;

      const zIn = document.createElement("button");
      zIn.type = "button";
      zIn.className = "ox-btn";
      zIn.textContent = "+";
      zIn.disabled = !hasDoc || s.zoom >= 2.5;
      zIn.onclick = () => this.#controller?.setZoom(s.zoom + 0.15);

      const pdfBtn = document.createElement("button");
      pdfBtn.type = "button";
      pdfBtn.className = "ox-btn primary";
      pdfBtn.textContent = "PDF";
      pdfBtn.disabled = !hasDoc;
      pdfBtn.onclick = () => void this.#controller?.downloadPdf();

      right.append(zOut, zLabel, zIn, pdfBtn);
      bar.append(left, right);
      wrap.appendChild(bar);
    }

    const stage = document.createElement("div");
    stage.className = "ox-stage";

    if (s.passwordRequired) {
      const form = document.createElement("form");
      form.className = "ox-pwd";
      const title = document.createElement("strong");
      title.textContent = "Password-Protected Document";
      const input = document.createElement("input");
      input.type = "password";
      input.placeholder = "Enter document password";
      const submit = document.createElement("button");
      submit.type = "submit";
      submit.className = "ox-btn primary";
      submit.style.width = "100%";
      submit.textContent = "Decrypt Locally";
      form.onsubmit = (e) => {
        e.preventDefault();
        if (input.value.trim()) void this.#controller?.submitPassword(input.value);
      };
      form.append(title, input, submit);
      stage.appendChild(form);
    } else if (s.loading) {
      const msg = document.createElement("div");
      msg.className = "ox-status";
      msg.textContent = "Rendering document in WebAssembly...";
      stage.appendChild(msg);
    } else if (s.error) {
      const msg = document.createElement("div");
      msg.className = "ox-error";
      msg.textContent = s.error;
      stage.appendChild(msg);
    } else if (s.svg) {
      const pageHost = document.createElement("div");
      pageHost.className = "ox-page";
      pageHost.style.transform = `scale(${s.zoom})`;
      pageHost.innerHTML = s.svg;
      stage.appendChild(pageHost);
    } else {
      const msg = document.createElement("div");
      msg.className = "ox-status";
      msg.textContent = "No document loaded";
      stage.appendChild(msg);
    }

    wrap.appendChild(stage);
    root.appendChild(wrap);
  }
}

/**
 * Register `<oxpage-viewer>` (or a custom tag name) with the browser's `CustomElementRegistry`.
 * Safe to call multiple times or in SSR environments (no-op when `customElements` is unavailable).
 */
export function defineOxPageElement(tagName = "oxpage-viewer"): void {
  if (typeof customElements === "undefined") return;
  if (!customElements.get(tagName)) {
    customElements.define(tagName, OxPageViewerElement);
  }
}
