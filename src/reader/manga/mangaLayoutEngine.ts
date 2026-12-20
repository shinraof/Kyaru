import type {
  MangaOcrBlock,
  MangaPageInfo,
  MediaCategory,
  ReadingEventInput,
} from "../../services/types";

export type MangaPageMode = "single" | "spread" | "long_strip";
export type MangaZoomMode =
  | "fit_screen"
  | "fit_height"
  | "fit_width"
  | "original";
export type MokuroDisplayMode = "hover" | "always" | "outline";
export type MangaReadingDirection = "rtl" | "ltr";

export interface MokuroPercentRect {
  leftPct: number;
  topPct: number;
  widthPct: number;
  heightPct: number;
}

export function normalizeMangaPageMode(
  raw: string | null | undefined,
): MangaPageMode {
  if (raw === "single" || raw === "spread" || raw === "long_strip") {
    return raw;
  }
  return "spread";
}

export function normalizeMangaZoomMode(
  raw: string | null | undefined,
): MangaZoomMode {
  if (
    raw === "fit_screen" ||
    raw === "fit_height" ||
    raw === "fit_width" ||
    raw === "original"
  ) {
    return raw;
  }
  return "fit_screen";
}

export function normalizeMokuroDisplayMode(
  raw: string | null | undefined,
): MokuroDisplayMode {
  if (raw === "hover" || raw === "always" || raw === "outline") {
    return raw;
  }
  return "hover";
}

export function normalizeMangaDirection(
  raw: string | null | undefined,
): MangaReadingDirection {
  return raw === "ltr" ? "ltr" : "rtl";
}

export function isLandscapeMangaPage(
  page: Pick<MangaPageInfo, "width" | "height">,
): boolean {
  return page.width > 0 && page.height > 0 && page.width > page.height * 1.15;
}

export function buildMangaSpreads(
  pages: Array<Pick<MangaPageInfo, "width" | "height">>,
  pageMode: MangaPageMode,
  firstPageSingle: boolean,
): number[][] {
  if (pages.length === 0) return [];
  if (pageMode === "single" || pageMode === "long_strip") {
    return pages.map((_, idx) => [idx]);
  }

  const spreads: number[][] = [];
  let i = 0;
  while (i < pages.length) {
    if (i === 0 && firstPageSingle) {
      spreads.push([0]);
      i += 1;
      continue;
    }
    const current = pages[i];
    if (current && isLandscapeMangaPage(current)) {
      spreads.push([i]);
      i += 1;
      continue;
    }
    const next = pages[i + 1];
    if (next && !isLandscapeMangaPage(next)) {
      spreads.push([i, i + 1]);
      i += 2;
      continue;
    }
    spreads.push([i]);
    i += 1;
  }
  return spreads;
}

export function findSpreadIndexForPage(
  spreads: number[][],
  pageIndex: number,
): number {
  if (spreads.length === 0) return 0;
  const idx = spreads.findIndex((spread) => spread.includes(pageIndex));
  if (idx >= 0) return idx;
  if (pageIndex <= 0) return 0;
  return spreads.length - 1;
}

export function orderSpreadForDirection(
  pageIndices: number[],
  direction: MangaReadingDirection,
): number[] {
  const copy = [...pageIndices];
  return direction === "rtl" ? copy.reverse() : copy;
}

function clamp(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.max(min, Math.min(max, value));
}

export function computeMokuroBlockPercentRect(
  block: Pick<MangaOcrBlock, "box">,
  pageWidth: number,
  pageHeight: number,
): MokuroPercentRect {
  if (pageWidth <= 0 || pageHeight <= 0) {
    return { leftPct: 0, topPct: 0, widthPct: 0, heightPct: 0 };
  }
  const [rawX1, rawY1, rawX2, rawY2] = block.box;
  const x1 = Math.min(rawX1, rawX2);
  const y1 = Math.min(rawY1, rawY2);
  const x2 = Math.max(rawX1, rawX2);
  const y2 = Math.max(rawY1, rawY2);

  const leftPct = clamp((x1 / pageWidth) * 100, 0, 100);
  const topPct = clamp((y1 / pageHeight) * 100, 0, 100);
  const rightPct = clamp((x2 / pageWidth) * 100, leftPct, 100);
  const bottomPct = clamp((y2 / pageHeight) * 100, topPct, 100);

  return {
    leftPct,
    topPct,
    widthPct: clamp(rightPct - leftPct, 0, 100 - leftPct),
    heightPct: clamp(bottomPct - topPct, 0, 100 - topPct),
  };
}

export function computeMokuroFontSizePx(
  block: Pick<MangaOcrBlock, "fontSize">,
  renderedWidth: number,
  naturalWidth: number,
  fontScale: number,
): number {
  const baseFont = block.fontSize > 0 ? block.fontSize : 20;
  const ratio =
    naturalWidth > 0 && renderedWidth > 0 ? renderedWidth / naturalWidth : 1;
  const safeScale = clamp(fontScale, 0.5, 2.5);
  return clamp(baseFont * ratio * safeScale, 10, 72);
}

export interface BuildMangaPageTelemetryInput {
  workUid: string;
  unitUid: string;
  category: MediaCategory;
  subcategory: string;
  page: MangaPageInfo;
  nowMs: number;
}

export function buildMangaPageTelemetryEvents({
  workUid,
  unitUid,
  category,
  subcategory,
  page,
  nowMs,
}: BuildMangaPageTelemetryInput): ReadingEventInput[] {
  const nonEmptyBlocks = page.blocks.filter(
    (block) => block.text.trim().length > 0,
  );

  if (nonEmptyBlocks.length === 0) {
    return [
      {
        workUid,
        unitUid,
        category,
        subcategory,
        rawText: "",
        pagesDelta: 1,
        source: "kyaru:manga",
        externalLineId: `${unitUid}:p${page.index}:page`,
        timestampMs: nowMs,
      },
    ];
  }

  return nonEmptyBlocks.map((block, idx) => ({
    workUid,
    unitUid,
    category,
    subcategory,
    rawText: block.text.trim(),
    pagesDelta: idx === 0 ? 1 : 0,
    source: "kyaru:manga",
    externalLineId: `${unitUid}:p${page.index}:b${block.blockIndex}`,
    timestampMs: nowMs + idx,
  }));
}
