import type {
  HoshiHighlightColor,
  MediaAssetKind,
  MediaCategory,
  UnitReaderProgress,
} from "../services/types";

export type ReaderSurface = "epub" | "manga" | "video" | "audio";
export type KyaruReaderTheme = "kyaru-light" | "kyaru-dark";
export type EpubFuriganaMode = "visible" | "dimmed" | "hover" | "hidden";

export function normalizeEpubReaderTheme(
  raw: string | null | undefined,
  fallbackMode: "light" | "dark",
): KyaruReaderTheme {
  const clean = raw?.trim().toLowerCase();
  if (
    clean === "kyaru-light" ||
    clean === "light" ||
    clean === "paper" ||
    clean === "sepia"
  ) {
    return "kyaru-light";
  }
  if (
    clean === "kyaru-dark" ||
    clean === "dark" ||
    clean === "night" ||
    clean === "oled"
  ) {
    return "kyaru-dark";
  }
  return fallbackMode === "light" ? "kyaru-light" : "kyaru-dark";
}

export function normalizeFuriganaMode(
  raw: string | null | undefined,
): EpubFuriganaMode {
  const clean = raw?.trim().toLowerCase();
  if (
    clean === "visible" ||
    clean === "dimmed" ||
    clean === "hover" ||
    clean === "hidden"
  ) {
    return clean;
  }
  return "visible";
}

export const DEFAULT_READER_PROGRESS: UnitReaderProgress = {
  schemaVersion: 1,
  activeSurface: null,
  percentComplete: 0,
  epub: null,
  manga: null,
  playback: null,
  updatedAt: 0,
  lastOpenedAt: null,
};

export const HOSHI_HIGHLIGHT_SWATCHES: Record<
  HoshiHighlightColor,
  { label: string; dotHex: string; chipStyle: string }
> = {
  yellow: {
    label: "Yellow",
    dotHex: "#eab308",
    chipStyle: "bg-amber-500/15 text-amber-300 border-amber-500/35",
  },
  green: {
    label: "Green",
    dotHex: "#22c55e",
    chipStyle: "bg-emerald-500/15 text-emerald-300 border-emerald-500/35",
  },
  blue: {
    label: "Blue",
    dotHex: "#3b82f6",
    chipStyle: "bg-sky-500/15 text-sky-300 border-sky-500/35",
  },
  pink: {
    label: "Pink",
    dotHex: "#ec4899",
    chipStyle: "bg-pink-500/15 text-pink-300 border-pink-500/35",
  },
  purple: {
    label: "Purple",
    dotHex: "#a855f7",
    chipStyle: "bg-purple-500/15 text-purple-300 border-purple-500/35",
  },
};

export function parseUnitReaderProgress(
  rawJson: string | null | undefined,
): UnitReaderProgress {
  const trimmed = rawJson?.trim() ?? "";
  if (!trimmed || trimmed === "{}") {
    return { ...DEFAULT_READER_PROGRESS };
  }
  try {
    const parsed = JSON.parse(trimmed) as Partial<UnitReaderProgress>;
    if (!parsed || typeof parsed !== "object") {
      return { ...DEFAULT_READER_PROGRESS };
    }
    return {
      ...DEFAULT_READER_PROGRESS,
      ...parsed,
      schemaVersion:
        typeof parsed.schemaVersion === "number" ? parsed.schemaVersion : 1,
      percentComplete:
        typeof parsed.percentComplete === "number" &&
        Number.isFinite(parsed.percentComplete)
          ? Math.max(0, Math.min(100, parsed.percentComplete))
          : 0,
      updatedAt: typeof parsed.updatedAt === "number" ? parsed.updatedAt : 0,
    };
  } catch {
    return { ...DEFAULT_READER_PROGRESS };
  }
}

export function inferSurfaceForWorkAndAsset(
  category: MediaCategory,
  subcategory: string,
  assetKind?: MediaAssetKind | null,
): ReaderSurface {
  if (assetKind === "epub") return "epub";
  if (assetKind === "manga") return "manga";
  if (assetKind === "video") return "video";
  if (assetKind === "audio") return "audio";

  const sub = subcategory.trim().toLowerCase();
  if (
    category === "Listening" ||
    sub.includes("podcast") ||
    sub.includes("audiobook") ||
    sub.includes("audio") ||
    sub.includes("drama cd") ||
    sub.includes("radio")
  ) {
    return "audio";
  }
  if (
    category === "Watching" ||
    sub.includes("anime") ||
    sub.includes("movie") ||
    sub.includes("video") ||
    sub.includes("drama")
  ) {
    return "video";
  }
  if (
    sub.includes("manga") ||
    sub.includes("comic") ||
    sub.includes("manhwa") ||
    sub.includes("webtoon")
  ) {
    return "manga";
  }
  return "epub";
}

export function computePercentComplete(progress: UnitReaderProgress): number {
  if (
    typeof progress.percentComplete === "number" &&
    Number.isFinite(progress.percentComplete) &&
    progress.percentComplete > 0
  ) {
    return Math.max(0, Math.min(100, progress.percentComplete));
  }
  if (progress.epub?.bookmark) {
    return Math.max(
      0,
      Math.min(100, progress.epub.bookmark.progress * 100),
    );
  }
  if (progress.manga && progress.manga.totalPages > 0) {
    return Math.max(
      0,
      Math.min(100, (progress.manga.currentPage / progress.manga.totalPages) * 100),
    );
  }
  if (progress.playback && progress.playback.durationSeconds > 0) {
    return Math.max(
      0,
      Math.min(
        100,
        (progress.playback.positionSeconds / progress.playback.durationSeconds) *
          100,
      ),
    );
  }
  return 0;
}

export function formatTimestampSeconds(totalSeconds: number): string {
  const safe = Math.max(0, Math.floor(totalSeconds));
  const hrs = Math.floor(safe / 3600);
  const mins = Math.floor((safe % 3600) / 60);
  const secs = safe % 60;
  if (hrs > 0) {
    return `${hrs}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  }
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

export function formatUnitProgressSummary(
  progress: UnitReaderProgress,
  category: MediaCategory,
  subcategory: string,
): string | null {
  const surface =
    (progress.activeSurface as ReaderSurface | undefined) ??
    inferSurfaceForWorkAndAsset(category, subcategory, null);
  const pct = computePercentComplete(progress);

  if (surface === "epub" && progress.epub?.bookmark) {
    const ch = progress.epub.bookmark.chapterIndex + 1;
    const bmPct = Math.round(progress.epub.bookmark.progress * 100);
    return `Ch.${ch} · ${bmPct}%`;
  }
  if (surface === "manga" && progress.manga) {
    if (progress.manga.totalPages > 0) {
      return `p.${progress.manga.currentPage}/${progress.manga.totalPages} · ${Math.round(pct)}%`;
    }
    return `p.${progress.manga.currentPage}`;
  }
  if ((surface === "video" || surface === "audio") && progress.playback) {
    const pos = formatTimestampSeconds(progress.playback.positionSeconds);
    if (progress.playback.durationSeconds > 0) {
      return `${pos} / ${formatTimestampSeconds(progress.playback.durationSeconds)}`;
    }
    return pos;
  }
  if (pct > 0) {
    return `${Math.round(pct)}%`;
  }
  return null;
}

export function getMediaBadgeLabel(
  assetUri: string | null | undefined,
): string | null {
  const trimmed = assetUri?.trim();
  if (!trimmed) return null;
  const cleaned = trimmed.split("?")[0]?.split("#")[0] ?? trimmed;
  const ext = cleaned.includes(".")
    ? cleaned.slice(cleaned.lastIndexOf(".") + 1).trim().toUpperCase()
    : "";
  if (ext && ext.length <= 6 && /^[A-Z0-9]+$/.test(ext)) {
    return ext;
  }
  if (/^https?:\/\//i.test(trimmed)) {
    return "STREAM";
  }
  return "MEDIA";
}

export function inferAssetKindFromName(
  fileNameOrUri: string | null | undefined,
): MediaAssetKind | null {
  const cleaned = (fileNameOrUri ?? "").split("?")[0]?.split("#")[0] ?? "";
  const dot = cleaned.lastIndexOf(".");
  if (dot < 0) return null;
  const ext = cleaned.slice(dot + 1).trim().toLowerCase();
  if (ext === "epub") return "epub";
  if (["cbz", "cbr", "zip", "pdf", "mokuro"].includes(ext)) return "manga";
  if (["mp4", "m4v", "mkv", "webm", "avi", "mov"].includes(ext)) return "video";
  if (["mp3", "m4a", "m4b", "flac", "ogg", "opus", "wav", "aac"].includes(ext)) {
    return "audio";
  }
  return null;
}
