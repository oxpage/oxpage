declare const __OXPAGE_ASSETS_HASH__: string | undefined;

const CACHE_PREFIX = "oxpage-assets-";
const ASSETS_HASH =
  typeof __OXPAGE_ASSETS_HASH__ === "string" && __OXPAGE_ASSETS_HASH__.length > 0
    ? __OXPAGE_ASSETS_HASH__
    : "dev";
const CACHE_NAME = `${CACHE_PREFIX}${ASSETS_HASH}`;

let cacheReadyPromise: Promise<Cache | null> | null = null;

function withVersionQuery(rawUrl: string): string {
  try {
    const u = new URL(rawUrl, typeof window !== "undefined" ? window.location.href : "https://oxpage.cc/");
    u.searchParams.set("v", ASSETS_HASH);
    return u.href;
  } catch {
    return rawUrl.includes("?") ? `${rawUrl}&v=${ASSETS_HASH}` : `${rawUrl}?v=${ASSETS_HASH}`;
  }
}

async function openVersionedCache(): Promise<Cache | null> {
  if (typeof caches === "undefined") return null;
  if (!cacheReadyPromise) {
    cacheReadyPromise = (async () => {
      try {
        // Automatically evict stale font/sample cache buckets from previous releases
        const keys = await caches.keys();
        await Promise.all(
          keys
            .filter((k) => k.startsWith(CACHE_PREFIX) && k !== CACHE_NAME)
            .map((k) => caches.delete(k)),
        );
        return await caches.open(CACHE_NAME);
      } catch {
        return null;
      }
    })();
  }
  return cacheReadyPromise;
}

/**
 * Fetch static binary assets (fonts, sample documents) with content-hashed URLs
 * (`?v=<hash>`) and versioned Cache Storage.
 * - Unchanged UI/WASM releases keep the exact same font/sample cache (0 ms repeat load).
 * - Updating any font or sample file automatically changes the content hash, busts
 *   immutable CDN caches (Cloudflare / EdgeOne), and deletes old browser cache buckets.
 */
export async function fetchCachedBytes(url: string): Promise<Uint8Array | null> {
  const versionedUrl = withVersionQuery(url);
  try {
    const cache = await openVersionedCache();
    if (cache) {
      const cached = await cache.match(versionedUrl);
      if (cached && cached.ok) {
        return new Uint8Array(await cached.arrayBuffer());
      }
      const res = await fetch(versionedUrl);
      if (!res.ok) return null;
      try {
        await cache.put(versionedUrl, res.clone());
      } catch {
        // Ignore quota or opaque cache errors
      }
      return new Uint8Array(await res.arrayBuffer());
    }
  } catch {
    // Fall through to plain fetch in restricted contexts (e.g. private iframes)
  }

  try {
    const res = await fetch(versionedUrl);
    if (!res.ok) return null;
    return new Uint8Array(await res.arrayBuffer());
  } catch {
    return null;
  }
}
