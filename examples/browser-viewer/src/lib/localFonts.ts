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
  // Chinese Office / Windows / macOS / Gov / WPS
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
  "simkai",
  "楷体",
  "fangsong",
  "stfangsong",
  "simfang",
  "仿宋",
  "dengxian",
  "等线",
  "stsong",
  "stheiti",
  "stxihei",
  "stzhongsong",
  "pingfang",
  "苹方",
  "songti",
  "heiti",
  "华文",
  "lisu",
  "隶书",
  "youyuan",
  "幼圆",
  "方正",
  "fzxbs",
  "fzss",
  "fzht",
  "fzkt",
  "fzfs",
  "source han",
  "思源",
  "noto sans sc",
  "noto serif sc",
  "noto sans cjk",
  "noto serif cjk",
  "wenquanyi",
  "文泉驿",
  "wqy",
  "harmonyos",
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
  // Western, Linux & Math Office core families
  "calibri",
  "cambria",
  "carlito",
  "caladea",
  "arial",
  "helvetica",
  "times new roman",
  "courier new",
  "consolas",
  "segoe ui",
  "tahoma",
  "verdana",
  "georgia",
  "trebuchet",
  "liberation sans",
  "liberation serif",
  "liberation mono",
  "dejavu sans",
  "dejavu serif",
  "symbol",
  "wingdings",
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

function isStandardStyle(styleRaw: string): boolean {
  const style = styleRaw.trim().toLowerCase();
  if (!style) return true;
  return [
    "regular",
    "normal",
    "bold",
    "italic",
    "bold italic",
    "oblique",
    "medium",
    "roman",
    "book",
    "semibold",
    "demibold",
    "w3",
    "w4",
    "w6",
    "常规",
    "标准",
    "正常",
    "粗体",
    "加粗",
    "斜体",
    "中等",
    "中黑",
  ].some((ok) => style === ok || style.includes(ok));
}

function isPriorityOfficeFont(fd: LocalFontData): boolean {
  const fam = fd.family.trim().toLowerCase();
  const full = fd.fullName.trim().toLowerCase();
  if (!isStandardStyle(fd.style)) {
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

  // Chromium resolves to [] instead of rejecting when Local Font permission is denied/dismissed.
  if (allFonts.length === 0) {
    try {
      if (typeof navigator !== "undefined" && "permissions" in navigator) {
        const status = await navigator.permissions.query({ name: "local-fonts" as PermissionName });
        if (status.state === "denied") {
          return { loadedBlobs: 0, matchedFamilies: 0, familySample: [], denied: true };
        }
      }
    } catch {
      // ignore unsupported permission query
    }
    return { loadedBlobs: 0, matchedFamilies: 0, familySample: [], denied: false };
  }

  let matched = allFonts.filter(isPriorityOfficeFont);
  if (matched.length === 0) {
    // Fallback for minimal Linux / custom desktop font setups: take up to 12 standard faces
    matched = allFonts.filter((fd) => isStandardStyle(fd.style)).slice(0, 12);
  }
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
