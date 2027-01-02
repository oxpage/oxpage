import type { OxPageMetadata, SheetViewportOptions } from "./index.js";

/** Minimal MessagePort / Worker interface supported by both browsers and Node.js `MessageChannel`. */
export interface WorkerPortLike {
  postMessage(message: unknown, transfer?: Transferable[]): void;
  addEventListener(type: "message", listener: (event: MessageEvent<unknown>) => void): void;
  removeEventListener(type: "message", listener: (event: MessageEvent<unknown>) => void): void;
  addEventListener(type: "error", listener: (event: Event) => void): void;
  removeEventListener(type: "error", listener: (event: Event) => void): void;
  addEventListener(type: "messageerror", listener: (event: Event) => void): void;
  removeEventListener(type: "messageerror", listener: (event: Event) => void): void;
  start?: () => void;
  terminate?: () => void;
  close?: () => void;
}

export type WorkerFontPayload =
  | { kind: "url"; url: string }
  | { kind: "bytes"; bytes: Uint8Array };

export type WorkerRequestPayload =
  | {
      type: "init";
      wasm?: Uint8Array | string;
      fonts?: WorkerFontPayload[];
    }
  | {
      type: "loadFont";
      font: WorkerFontPayload;
    }
  | {
      type: "fontFaceCount";
    }
  | {
      type: "open";
      filename: string;
      bytes: Uint8Array;
      password?: string;
    }
  | {
      type: "renderPageSvg";
      docId: number;
      pageIndex: number;
    }
  | {
      type: "renderPagePng";
      docId: number;
      pageIndex: number;
      dpi: number;
    }
  | {
      type: "renderSheetViewportSvg";
      docId: number;
      sheetIndex: number;
      viewport: SheetViewportOptions;
    }
  | {
      type: "exportPdf";
      docId: number;
    }
  | {
      type: "disposeDoc";
      docId: number;
    }
  | {
      type: "disposeEngine";
    };

export interface WorkerRequestMessage {
  id: number;
  payload: WorkerRequestPayload;
}

export type WorkerSuccessData =
  | { type: "init"; fontFaceCount: number }
  | { type: "loadFont"; fontFaceCount: number }
  | { type: "fontFaceCount"; fontFaceCount: number }
  | { type: "open"; docId: number; metadata: OxPageMetadata }
  | { type: "renderPageSvg"; svg: string }
  | { type: "renderPagePng"; bytes: Uint8Array }
  | { type: "renderSheetViewportSvg"; svg: string }
  | { type: "exportPdf"; bytes: Uint8Array }
  | { type: "disposeDoc" }
  | { type: "disposeEngine" };

export type WorkerResponseMessage =
  | { id: number; ok: true; data: WorkerSuccessData }
  | { id: number; ok: false; error: string };
