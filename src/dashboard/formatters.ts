import type { DatePrecision, MediaCategory } from "../services/types";

export const CATEGORIES: MediaCategory[] = [
  "Watching",
  "Listening",
  "Reading",
  "Playing",
];

export function isClockPacedCategory(
  category: MediaCategory | null | undefined,
): boolean {
  return category === "Watching" || category === "Listening";
}

export function isMangaSubcategory(subcategory: string): boolean {
  const lower = subcategory.trim().toLowerCase();
  return lower.includes("manga") || lower.includes("comic");
}

export function formatDuration(seconds: number): string {
  const safe = Math.max(0, Math.round(seconds));
  const hrs = Math.floor(safe / 3600);
  const mins = Math.floor((safe % 3600) / 60);
  const secs = safe % 60;
  if (hrs > 0) {
    return mins > 0 ? `${hrs}h ${mins}m` : `${hrs}h`;
  }
  if (mins > 0) {
    return `${mins}m`;
  }
  return `${secs}s`;
}

export function formatHours(seconds: number): string {
  const hrs = Math.max(0, seconds) / 3600;
  return `${hrs.toFixed(hrs >= 10 ? 1 : 2)}h`;
}

export function formatWorkSpeed(
  category: MediaCategory,
  subcategory: string,
  cph: number,
  pph: number,
  studyRatio: number,
): string {
  if (isClockPacedCategory(category)) {
    return studyRatio > 0 ? `${studyRatio.toFixed(2)}x study/runtime` : "—";
  }
  if (category === "Reading" && isMangaSubcategory(subcategory)) {
    const parts: string[] = [];
    if (pph > 0) parts.push(`${Math.round(pph).toLocaleString()} pph`);
    if (cph > 0) parts.push(`${Math.round(cph).toLocaleString()} cph`);
    return parts.length > 0 ? parts.join(" · ") : "—";
  }
  return cph > 0 ? `${Math.round(cph).toLocaleString()} cph` : "—";
}

export function formatPrecisionDate(
  anchorDate: string,
  precision: DatePrecision,
): string {
  if (precision === "year") {
    return anchorDate.slice(0, 4);
  }
  if (precision === "month") {
    return anchorDate.slice(0, 7);
  }
  return anchorDate;
}

export function todayIsoDate(): string {
  const d = new Date();
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

export function shiftIsoDate(isoDate: string, deltaDays: number): string {
  const [y, m, d] = isoDate.split("-").map((n) => Number.parseInt(n, 10));
  const dt = new Date(Date.UTC(y, (m || 1) - 1, d || 1));
  dt.setUTCDate(dt.getUTCDate() + deltaDays);
  const yy = dt.getUTCFullYear();
  const mm = String(dt.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(dt.getUTCDate()).padStart(2, "0");
  return `${yy}-${mm}-${dd}`;
}

export function formatSessionSourceLabel(source: string): string {
  const trimmed = source.trim();
  const lower = trimmed.toLowerCase();
  if (!lower) return "";
  if (lower === "kyaru:epub" || lower.startsWith("kyaru:epub:")) {
    return "EPUB";
  }
  if (lower === "kyaru:manga" || lower.startsWith("kyaru:manga:")) {
    return "MANGA";
  }
  if (lower === "kyaru:video" || lower.startsWith("kyaru:video:")) {
    return "VIDEO";
  }
  if (lower === "manual") return "MANUAL";
  if (lower === "csv") return "CSV";
  if (lower === "gsm_import" || lower === "gsm" || lower.startsWith("gsm:")) {
    return "GSM";
  }
  if (lower.startsWith("http")) return "API";
  if (lower === "live" || lower === "event") return "LIVE";
  return trimmed.toUpperCase();
}
