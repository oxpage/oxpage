import type { FontSource } from "./index.js";

/** Engine interface accepted by {@link FontShardLoader} (supports both `OxPage` and `OxPageWorker`). */
export interface FontLoadTarget {
  loadFont(source: FontSource): Promise<number>;
  readonly fontFaceCount: number;
}

export interface FontShard {
  /** Unique shard identifier (e.g. `"cjk-common"`, `"cjk-full"`, `"latin-carlito"`). */
  id: string;
  /** URL or raw bytes for the TrueType/OpenType font shard. */
  source: FontSource;
  /** Optional loading tier (e.g. `"core"`, `"cjk-common"`, `"cjk-extended"`). */
  stage?: string;
  /**
   * Optional inclusive Unicode codepoint ranges covered by this shard (e.g. `[[0x4E00, 0x9FFF]]`).
   * Used by {@link FontShardLoader.ensureForText} to load only needed shards.
   */
  unicodeRanges?: ReadonlyArray<readonly [number, number]>;
}

export interface CreateFontShardLoaderOptions {
  /**
   * Optional custom fetcher (e.g. backed by Cache Storage) used when `shard.source` is a URL string.
   * When omitted, the engine loads the URL directly via `fetch()`.
   */
  fetchBytes?: (url: string) => Promise<Uint8Array | null>;
}

function textMatchesRanges(
  text: string,
  ranges: ReadonlyArray<readonly [number, number]>,
): boolean {
  for (let i = 0; i < text.length; ) {
    const cp = text.codePointAt(i);
    if (cp === undefined) break;
    i += cp > 0xffff ? 2 : 1;
    for (const [lo, hi] of ranges) {
      if (cp >= lo && cp <= hi) return true;
    }
  }
  return false;
}

/**
 * Incremental, deduplicated font shard loader for browser WASM deployments.
 * Lets apps preload a compact common CJK shard (~700 KB) on first paint and lazily fetch
 * full CJK / serif / Japanese fallback fonts only when needed.
 */
export class FontShardLoader {
  readonly #engine: FontLoadTarget;
  readonly #shards: readonly FontShard[];
  readonly #fetchBytes?: (url: string) => Promise<Uint8Array | null>;
  readonly #loaded = new Set<string>();
  readonly #inflight = new Map<string, Promise<number>>();

  constructor(
    engine: FontLoadTarget,
    shards: readonly FontShard[],
    options: CreateFontShardLoaderOptions = {},
  ) {
    this.#engine = engine;
    this.#shards = shards;
    this.#fetchBytes = options.fetchBytes;
  }

  /** Returns the IDs of all shards already loaded into the engine. */
  get loadedShardIds(): readonly string[] {
    return Array.from(this.#loaded);
  }

  isLoaded(shardId: string): boolean {
    return this.#loaded.has(shardId);
  }

  /** Load a single shard by ID (deduplicated across concurrent calls). */
  async ensureShard(shardId: string): Promise<number> {
    if (this.#loaded.has(shardId)) return this.#engine.fontFaceCount;
    const active = this.#inflight.get(shardId);
    if (active) return active;

    const shard = this.#shards.find((s) => s.id === shardId);
    if (!shard) {
      throw new Error(`Unknown font shard "${shardId}"`);
    }

    const job = (async () => {
      try {
        let source: FontSource = shard.source;
        if (this.#fetchBytes && (typeof source === "string" || source instanceof URL)) {
          const bytes = await this.#fetchBytes(String(source));
          if (!bytes) return this.#engine.fontFaceCount;
          source = bytes;
        }
        const total = await this.#engine.loadFont(source);
        this.#loaded.add(shardId);
        return total;
      } finally {
        this.#inflight.delete(shardId);
      }
    })();

    this.#inflight.set(shardId, job);
    return job;
  }

  /** Load all shards matching a given `stage` name in parallel (fetch) + sequential registration. */
  async ensureStage(stage: string): Promise<number> {
    const targets = this.#shards.filter((s) => s.stage === stage && !this.#loaded.has(s.id));
    if (targets.length === 0) return this.#engine.fontFaceCount;
    let total = this.#engine.fontFaceCount;
    const results = await Promise.all(targets.map((s) => this.ensureShard(s.id)));
    for (const r of results) total = Math.max(total, r);
    return total;
  }

  /** Inspect sample text and lazily load every unloaded shard whose Unicode ranges match. */
  async ensureForText(text: string): Promise<number> {
    const targets = this.#shards.filter(
      (s) =>
        !this.#loaded.has(s.id) &&
        s.unicodeRanges &&
        s.unicodeRanges.length > 0 &&
        textMatchesRanges(text, s.unicodeRanges),
    );
    if (targets.length === 0) return this.#engine.fontFaceCount;
    let total = this.#engine.fontFaceCount;
    const results = await Promise.all(targets.map((s) => this.ensureShard(s.id)));
    for (const r of results) total = Math.max(total, r);
    return total;
  }
}

/** Create an incremental {@link FontShardLoader} bound to an `OxPage` or `OxPageWorker` instance. */
export function createFontShardLoader(
  engine: FontLoadTarget,
  shards: readonly FontShard[],
  options?: CreateFontShardLoaderOptions,
): FontShardLoader {
  return new FontShardLoader(engine, shards, options);
}
