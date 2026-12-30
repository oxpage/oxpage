export interface LocalFontData {
  family: string;
  fullName: string;
  postscriptName: string;
  style: string;
  blob(): Promise<Blob>;
}

interface WindowWithLocalFonts extends Window {
  queryLocalFonts?: (options?: { postscriptNames?: string[] }) => Promise<LocalFontData[]>;
}

const OFFICE_FAMILY_KEYWORDS = [
  // Chinese Office / Windows / macOS
  "microsoft yahei",
  "微软雅黑",
  "simsun",
  "nsimsun",
  "宋体",
  "新宋体",
  "simhei",
  "黑体",
  "kaiti",
  "stkaiti",
  "楷体",
  "fangsong",
  "stfangsong",
  "仿宋",
  "dengxian",
  "等线",
  "stsong",
  "stheiti",
  "pingfang",
  "songti",
  "heiti",
  "华文",
  // Japanese Office / Windows / macOS
  "ms gothic",
  "ms pgothic",
  "ｍｓ ゴシック",
  "ｍｓ ｐゴシック",
  "ms mincho",
  "ms pmincho",
  "ｍｓ 明朝",
  "ｍｓ ｐ明朝",
  "meiryo",
  "メイリオ",
  "yu gothic",
  "游ゴシック",
  "yu mincho",
  "游明朝",
  "hiragino",
  // Western & Math Office core families
  "calibri",
  "cambria",
  "arial",
  "times new roman",
  "courier new",
  "consolas",
  "segoe ui",
  "symbol",
  "wingdings",
  "noto sans cjk",
  "noto serif cjk",
];

const MAX_SINGLE_FONT_BYTES = 36 * 1024 * 1024;
const MAX_TOTAL_FONT_BYTES = 180 * 1024 * 1024;

interface NavigatorWithUAData extends Navigator {
  userAgentData?: { mobile?: boolean };
}

export function isMobileBrowser(): boolean {
  if (typeof window === "undefined" || typeof navigator === "undefined") return false;
  const nav = navigator as NavigatorWithUAData;
  if (nav.userAgentData?.mobile === true) return true;
  if (/Android|iPhone|iPad|iPod|Mobile|HarmonyOS|MicroMessenger|WeChat|MQQBrowser|UCBrowser/i.test(navigator.userAgent)) {
    return true;
  }
  if (typeof window.matchMedia === "function" && window.matchMedia("(pointer: coarse)").matches && window.innerWidth < 1024) {
    return true;
  }
  return false;
}

export function supportsLocalFontAccess(): boolean {
  if (typeof window === "undefined") return false;
  // W3C Local Font Access API is desktop-only in Chromium; Android/iOS WebViews may expose a stub that rejects or returns empty.
  if (isMobileBrowser()) return false;
  return typeof (window as WindowWithLocalFonts).queryLocalFonts === "function";
}

/**
 * Check whether the user already granted Local Font Access permission on a previous visit
 * so returning visitors get automatic silent system-font sync with zero extra clicks.
 */
export async function isLocalFontAccessGranted(): Promise<boolean> {
  if (!supportsLocalFontAccess()) return false;
  try {
    if (typeof navigator === "undefined" || !("permissions" in navigator)) return false;
    const status = await navigator.permissions.query({ name: "local-fonts" as PermissionName });
    return status.state === "granted";
  } catch {
    return false;
  }
}

function isPriorityOfficeFont(fd: LocalFontData): boolean {
  const fam = fd.family.trim().toLowerCase();
  const full = fd.fullName.trim().toLowerCase();
  const style = fd.style.trim().toLowerCase();
  // Keep Regular / Bold / Italic weights; skip rare Light/Condensed/Black variants to save RAM
  if (
    style &&
    !["regular", "normal", "bold", "italic", "bold italic", "oblique", "medium", "roman", "w3", "w6"].some(
      (ok) => style === ok || style.includes(ok),
    )
  ) {
    return false;
  }
  return OFFICE_FAMILY_KEYWORDS.some((kw) => fam.includes(kw) || full.includes(kw));
}

export interface LocalFontSyncResult {
  loadedBlobs: number;
  matchedFamilies: number;
  familySample: string[];
  denied: boolean;
}

/**
 * Request user permission via the W3C Local Font Access API (Chrome / Edge 103+)
 * and load matching Office / CJK / Japanese / Math system font bytes directly into
 * the local WebAssembly sandbox (zero server upload).
 */
export async function syncLocalOfficeFonts(
  loadIntoEngine: (bytes: Uint8Array) => Promise<number>,
): Promise<LocalFontSyncResult> {
  const query = (window as WindowWithLocalFonts).queryLocalFonts;
  if (!query) {
    return { loadedBlobs: 0, matchedFamilies: 0, familySample: [], denied: false };
  }

  let allFonts: LocalFontData[];
  try {
    allFonts = await query();
  } catch {
    return { loadedBlobs: 0, matchedFamilies: 0, familySample: [], denied: true };
  }

  const matched = allFonts.filter(isPriorityOfficeFont);
  const uniqueFamilies = Array.from(new Set(matched.map((f) => f.family.trim()).filter(Boolean)));
  const matchedFamilies = uniqueFamilies.length;
  const familySample = uniqueFamilies.slice(0, 8);
  const seenSignatures = new Set<string>();
  let loadedBlobs = 0;
  let totalBytes = 0;

  for (const fd of matched) {
    if (totalBytes >= MAX_TOTAL_FONT_BYTES) break;
    try {
      const blob = await fd.blob();
      if (blob.size === 0 || blob.size > MAX_SINGLE_FONT_BYTES) continue;
      const bytes = new Uint8Array(await blob.arrayBuffer());
      // Deduplicate shared .ttc TrueType Collection blobs across faces in the same collection
      const headSlice = bytes.subarray(0, Math.min(64, bytes.length));
      let headHash = 2166136261;
      for (let i = 0; i < headSlice.length; i++) {
        headHash ^= headSlice[i];
        headHash = Math.imul(headHash, 16777619);
      }
      const sig = `${bytes.byteLength}:${headHash >>> 0}`;
      if (seenSignatures.has(sig)) continue;
      seenSignatures.add(sig);

      await loadIntoEngine(bytes);
      loadedBlobs += 1;
      totalBytes += bytes.byteLength;
    } catch {
      // Skip unreadable face and continue
    }
  }

  return { loadedBlobs, matchedFamilies, familySample, denied: false };
}
