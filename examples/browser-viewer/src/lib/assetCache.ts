const CACHE_NAME = "oxpage-assets-v1";

/**
 * Fetch static binary assets (fonts, sample documents) with persistent browser
 * Cache Storage so repeat visits stay instant (0 ms network) even behind hosts
 * with short HTTP max-age headers like GitHub Pages.
 */
export async function fetchCachedBytes(url: string): Promise<Uint8Array | null> {
  try {
    if (typeof caches !== "undefined") {
      const cache = await caches.open(CACHE_NAME);
      const cached = await cache.match(url);
      if (cached && cached.ok) {
        return new Uint8Array(await cached.arrayBuffer());
      }
      const res = await fetch(url);
      if (!res.ok) return null;
      try {
        await cache.put(url, res.clone());
      } catch {
        // Ignore quota or opaque cache errors
      }
      return new Uint8Array(await res.arrayBuffer());
    }
  } catch {
    // Fall through to plain fetch in restricted contexts (e.g. private iframes)
  }

  try {
    const res = await fetch(url);
    if (!res.ok) return null;
    return new Uint8Array(await res.arrayBuffer());
  } catch {
    return null;
  }
}
