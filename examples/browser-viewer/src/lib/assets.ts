import type { Lang } from "@/data/i18n";

export const SITE_ORIGIN = "https://oxpage.cc";

export function isZhCnPathname(pathname: string = window.location.pathname): boolean {
  return /(?:^|\/)zh-CN(?:\/|$)/i.test(pathname);
}

const SITE_ROOT_URL =
  typeof window !== "undefined"
    ? new URL(isZhCnPathname(window.location.pathname) ? "../" : "./", window.location.href).href
    : "./";

/**
 * Resolve static asset URLs (`samples/...`, `oxpage-assets/...`) reliably from
 * both root (`/`) and localized subpath (`/zh-CN/`), even after client-side URL updates.
 */
export function assetUrl(relativePath: string): string {
  const clean = relativePath.replace(/^\.?\//, "");
  try {
    return new URL(clean, SITE_ROOT_URL).href;
  } catch {
    return `./${clean}`;
  }
}

export function buildLocalizedUrl(lang: Lang, hash: string): string {
  const root = new URL("./", SITE_ROOT_URL);
  return lang === "en" ? `${root.pathname}?lang=en${hash}` : `${root.pathname}${hash}`;
}

export interface SeoMetaPayload {
  lang: Lang;
  title: string;
  description: string;
  hash: string;
}

/**
 * Keep document `<title>`, `<html lang>`, `<meta name="description">`, OG tags,
 * and `<link rel="canonical">` synchronized across SPA views and EN / zh-CN switches.
 */
export function syncDocumentSeo({ lang, title, description }: SeoMetaPayload): void {
  if (typeof document === "undefined") return;
  const htmlLang = lang === "zh" ? "zh-CN" : "en";
  const canonicalUrl = lang === "en" ? `${SITE_ORIGIN}/?lang=en` : `${SITE_ORIGIN}/`;
  const ogImage = `${SITE_ORIGIN}/oxpage-assets/social-preview.png`;

  document.documentElement.lang = htmlLang;
  document.title = title;

  const setMeta = (selector: string, attr: string, value: string) => {
    const el = document.querySelector(selector);
    if (el) el.setAttribute(attr, value);
  };

  setMeta('meta[name="description"]', "content", description);
  setMeta('meta[property="og:title"]', "content", title);
  setMeta('meta[property="og:description"]', "content", description);
  setMeta('meta[property="og:url"]', "content", canonicalUrl);
  setMeta('meta[property="og:image"]', "content", ogImage);
  setMeta('meta[property="og:locale"]', "content", lang === "zh" ? "zh_CN" : "en_US");
  setMeta('meta[name="twitter:title"]', "content", title);
  setMeta('meta[name="twitter:description"]', "content", description);
  setMeta('meta[name="twitter:image"]', "content", ogImage);
  setMeta('link[rel="canonical"]', "href", canonicalUrl);
}
