import {
  cleanEpubTitle,
  DEFAULT_EPUB_STRIP_OPTIONS,
  type EpubStripOptions,
} from "../reader/epub/publisherTagStripper";
import { countMockHoshiChars, extractZipMapFromBytes } from "./mockEpub";
import type {
  MangaMokuroSource,
  MangaOcrBlock,
  MangaPageInfo,
  MangaSearchMatch,
  MangaVolumeManifest,
} from "./types";

export interface MockParsedManga {
  manifest: MangaVolumeManifest;
  pageUrls: Map<number, string>;
  objectUrlsToRevoke: string[];
  coverDataUrl?: string | null;
}

interface RawMokuroJson {
  title?: string;
  volume?: string;
  pages?: Array<{
    img_path?: string;
    img_width?: number;
    img_height?: number;
    blocks?: Array<{
      box: [number, number, number, number];
      vertical?: boolean;
      font_size?: number;
      lines?: string[];
    }>;
  }>;
}

function naturalCmp(a: string, b: string): number {
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
}

function mimeForImageName(name: string): string | null {
  const dot = name.lastIndexOf(".");
  if (dot < 0) return null;
  const ext = name.slice(dot + 1).toLowerCase();
  if (ext === "jpg" || ext === "jpeg") return "image/jpeg";
  if (ext === "png") return "image/png";
  if (ext === "webp") return "image/webp";
  if (ext === "gif") return "image/gif";
  if (ext === "avif") return "image/avif";
  if (ext === "bmp") return "image/bmp";
  return null;
}

function stemLower(path: string): string {
  const base = path.split("/").pop() ?? path;
  const dot = base.lastIndexOf(".");
  return (dot >= 0 ? base.slice(0, dot) : base).toLowerCase();
}

function bytesToDataUrl(bytes: Uint8Array, mime: string): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return `data:${mime};base64,${btoa(binary)}`;
}

function parseMokuroBlocks(
  rawBlocks: NonNullable<RawMokuroJson["pages"]>[number]["blocks"],
): { blocks: MangaOcrBlock[]; chars: number } {
  const blocks: MangaOcrBlock[] = [];
  let chars = 0;
  for (const [idx, b] of (rawBlocks ?? []).entries()) {
    const [x1, y1, x2, y2] = b.box ?? [0, 0, 0, 0];
    const lines = (b.lines ?? []).map((l) => String(l));
    const text = lines.join("").trim();
    const charCount = countMockHoshiChars(text);
    chars += charCount;
    const w = Math.abs(x2 - x1);
    const h = Math.abs(y2 - y1);
    const vertical = b.vertical ?? h >= w;
    const fontSize =
      typeof b.font_size === "number" && Number.isFinite(b.font_size) && b.font_size > 0
        ? b.font_size
        : Math.max(12, Math.min(64, (vertical ? w : h) / Math.max(1, lines.length * 1.45)));
    blocks.push({
      blockIndex: idx,
      box: [Math.min(x1, x2), Math.min(y1, y2), Math.max(x1, x2), Math.max(y1, y2)],
      vertical,
      fontSize,
      lines,
      text,
      charCount,
    });
  }
  return { blocks, chars };
}

function buildMangaSvgPage(opts: {
  pageNumber: number;
  title: string;
  accent: string;
  bg: string;
  bubbles: Array<{
    box: [number, number, number, number];
    lines: string[];
  }>;
}): string {
  const W = 800;
  const H = 1140;
  const bubbleSvg = opts.bubbles
    .map((b) => {
      const [x1, y1, x2, y2] = b.box;
      const bw = x2 - x1;
      const bh = y2 - y1;
      const cx = x1 + bw / 2;
      const cy = y1 + bh / 2;
      const lineEls = b.lines
        .map((line, i) => {
          const lx = x2 - 34 - i * 34;
          const ly = y1 + 38;
          return `<text x="${lx}" y="${ly}" fill="#171717" font-size="24" font-family="serif" writing-mode="tb" glyph-orientation-vertical="0">${line}</text>`;
        })
        .join("");
      return `
        <rect x="${x1 - 12}" y="${y1 - 12}" width="${bw + 24}" height="${bh + 24}" rx="48" fill="#ffffff" stroke="#1f2937" stroke-width="4" />
        <ellipse cx="${cx}" cy="${cy}" rx="${bw / 2 + 6}" ry="${bh / 2 + 6}" fill="#ffffff" />
        ${lineEls}
      `;
    })
    .join("");

  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}">
    <rect width="${W}" height="${H}" fill="${opts.bg}" />
    <rect x="40" y="42" width="720" height="500" rx="8" fill="#f8fafc" stroke="#1f2937" stroke-width="6" />
    <circle cx="240" cy="280" r="110" fill="${opts.accent}" opacity="0.22" />
    <path d="M90 542 L260 290 L460 542 Z" fill="${opts.accent}" opacity="0.16" />
    <rect x="40" y="576" width="346" height="492" rx="8" fill="#f1f5f9" stroke="#1f2937" stroke-width="6" />
    <rect x="414" y="576" width="346" height="492" rx="8" fill="#e2e8f0" stroke="#1f2937" stroke-width="6" />
    <text x="68" y="92" fill="#334155" font-size="20" font-weight="700" font-family="sans-serif">${opts.title} · P.${opts.pageNumber}</text>
    <line x1="40" y1="112" x2="760" y2="112" stroke="#cbd5e1" stroke-width="2" />
    ${bubbleSvg}
    <text x="400" y="1112" text-anchor="middle" fill="#64748b" font-size="18" font-family="monospace">${opts.pageNumber}</text>
  </svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

export function buildSeededYotsubaManga(unitUid: string): MockParsedManga {
  const specs: Array<{
    accent: string;
    bg: string;
    bubbles: Array<{ box: [number, number, number, number]; lines: string[] }>;
  }> = [
    {
      accent: "#22c55e",
      bg: "#f4f7f2",
      bubbles: [
        { box: [510, 140, 710, 460], lines: ["よつばと！", "第２巻の夏"] },
        { box: [90, 620, 290, 940], lines: ["あつい日は", "エアコンだ！"] },
      ],
    },
    {
      accent: "#0ea5e9",
      bg: "#f2f6f9",
      bubbles: [
        { box: [515, 140, 710, 450], lines: ["とーちゃん！", "アイス買いに", "いくぞー！"] },
        { box: [450, 630, 680, 960], lines: ["しょうがない", "スーパーへ", "いこうか。"] },
      ],
    },
    {
      accent: "#f59e0b",
      bg: "#f9f6ef",
      bubbles: [
        { box: [520, 150, 710, 470], lines: ["うわあー！", "つめたい", "ジュース！"] },
        { box: [90, 640, 310, 970], lines: ["こぼすなよ、", "よつば！"] },
      ],
    },
    {
      accent: "#ec4899",
      bg: "#f8f2f5",
      bubbles: [
        { box: [500, 145, 700, 460], lines: ["スーパーは", "すずしいな！"] },
        { box: [460, 630, 700, 960], lines: ["またアイス", "たべたい！"] },
      ],
    },
    {
      accent: "#8b5cf6",
      bg: "#f4f2f9",
      bubbles: [
        { box: [520, 145, 710, 460], lines: ["よるになって", "すずしい風。"] },
        { box: [85, 625, 310, 965], lines: ["きょうも", "たのしかった", "なー！"] },
      ],
    },
    {
      accent: "#14b8a6",
      bg: "#f1f7f6",
      bubbles: [
        { box: [495, 150, 710, 465], lines: ["あしたも", "おとなりへ", "あそびにいく"] },
        { box: [460, 640, 690, 955], lines: ["おやすみ、", "とーちゃん。"] },
      ],
    },
  ];

  const pageUrls = new Map<number, string>();
  const pages: MangaPageInfo[] = [];
  let cumulative = 0;

  for (const [idx, spec] of specs.entries()) {
    const svgUrl = buildMangaSvgPage({
      pageNumber: idx + 1,
      title: "よつばと! 2",
      accent: spec.accent,
      bg: spec.bg,
      bubbles: spec.bubbles,
    });
    pageUrls.set(idx, svgUrl);
    const blocks: MangaOcrBlock[] = [];
    let pageChars = 0;
    for (const [bIdx, bubble] of spec.bubbles.entries()) {
      const text = bubble.lines.join("").trim();
      const charCount = countMockHoshiChars(text);
      pageChars += charCount;
      blocks.push({
        blockIndex: bIdx,
        box: bubble.box,
        vertical: true,
        fontSize: 24,
        lines: bubble.lines,
        text,
        charCount,
      });
    }
    const start = cumulative;
    cumulative += pageChars;
    pages.push({
      index: idx,
      pageNumber: idx + 1,
      fileName: `${String(idx + 1).padStart(3, "0")}.svg`,
      imageUrl: svgUrl,
      width: 800,
      height: 1140,
      charCount: pageChars,
      cumulativeCharStart: start,
      cumulativeCharEnd: cumulative,
      blocks,
    });
  }

  return {
    manifest: {
      unitUid,
      title: "よつばと! 2",
      rawTitle: "よつばと! 2",
      strippedTags: [],
      volumeName: "よつばと! 2",
      pageCount: pages.length,
      hasMokuro: true,
      mokuroSource: "embedded",
      mokuroFileName: "yotsuba_02.mokuro",
      totalChars: cumulative,
      pages,
    },
    pageUrls,
    objectUrlsToRevoke: [],
    coverDataUrl: pageUrls.get(0) ?? null,
  };
}

export async function parseMockMangaZipBytes(
  unitUid: string,
  fileName: string,
  bytes: Uint8Array,
  stripOptions: EpubStripOptions = DEFAULT_EPUB_STRIP_OPTIONS,
): Promise<MockParsedManga> {
  const entries = await extractZipMapFromBytes(bytes);
  const decoder = new TextDecoder("utf-8");

  const imageEntries: Array<{ name: string; mime: string; data: Uint8Array }> = [];
  let embeddedMokuro: RawMokuroJson | null = null;
  let embeddedMokuroName: string | null = null;
  const legacyOcr = new Map<string, NonNullable<RawMokuroJson["pages"]>[number]>();

  for (const [rawName, data] of entries.entries()) {
    const norm = rawName.replace(/\\/g, "/");
    if (norm.startsWith("__MACOSX/")) continue;
    const base = norm.split("/").pop() ?? norm;
    if (base.startsWith(".")) continue;
    const mime = mimeForImageName(norm);
    if (mime) {
      imageEntries.push({ name: norm, mime, data });
      continue;
    }
    const lower = norm.toLowerCase();
    if (lower.endsWith(".mokuro") && !embeddedMokuro) {
      try {
        embeddedMokuro = JSON.parse(decoder.decode(data)) as RawMokuroJson;
        embeddedMokuroName = base;
      } catch {
        // ignore invalid embedded mokuro
      }
    } else if (lower.endsWith(".json") && lower.includes("_ocr/")) {
      try {
        const parsedPage = JSON.parse(decoder.decode(data)) as NonNullable<
          RawMokuroJson["pages"]
        >[number];
        legacyOcr.set(stemLower(norm), parsedPage);
      } catch {
        // ignore invalid json
      }
    }
  }

  if (imageEntries.length === 0) {
    throw new Error("Manga archive contains no supported images");
  }
  imageEntries.sort((a, b) => naturalCmp(a.name, b.name));

  const pageUrls = new Map<number, string>();
  const objectUrlsToRevoke: string[] = [];
  const pages: MangaPageInfo[] = [];
  let cumulative = 0;

  const mokuroByStem = new Map<string, NonNullable<RawMokuroJson["pages"]>[number]>();
  for (const p of embeddedMokuro?.pages ?? []) {
    if (p.img_path) {
      mokuroByStem.set(stemLower(p.img_path), p);
    }
  }

  let mokuroSource: MangaMokuroSource = "none";
  if (embeddedMokuro || legacyOcr.size > 0) {
    mokuroSource = "embedded";
  }

  for (const [idx, img] of imageEntries.entries()) {
    const dataUrl = bytesToDataUrl(img.data, img.mime);
    pageUrls.set(idx, dataUrl);
    const stem = stemLower(img.name);
    const ocrPage =
      mokuroByStem.get(stem) ??
      legacyOcr.get(stem) ??
      (embeddedMokuro?.pages &&
      embeddedMokuro.pages.length === imageEntries.length &&
      mokuroByStem.size === 0
        ? embeddedMokuro.pages[idx]
        : undefined);
    const { blocks, chars } = parseMokuroBlocks(ocrPage?.blocks);
    const start = cumulative;
    cumulative += chars;
    pages.push({
      index: idx,
      pageNumber: idx + 1,
      fileName: img.name.split("/").pop() ?? img.name,
      imageUrl: dataUrl,
      width: ocrPage?.img_width ?? 0,
      height: ocrPage?.img_height ?? 0,
      charCount: chars,
      cumulativeCharStart: start,
      cumulativeCharEnd: cumulative,
      blocks,
    });
  }

  const fallbackStem = fileName.replace(/\.[^.]+$/, "");
  const rawTitle =
    embeddedMokuro?.volume?.trim() ||
    embeddedMokuro?.title?.trim() ||
    fallbackStem;
  const cleaned = cleanEpubTitle(rawTitle, null, stripOptions);

  return {
    manifest: {
      unitUid,
      title: cleaned.cleaned,
      rawTitle: cleaned.raw,
      strippedTags: cleaned.strippedTags,
      volumeName: embeddedMokuro?.volume?.trim() || null,
      pageCount: pages.length,
      hasMokuro: mokuroSource !== "none",
      mokuroSource,
      mokuroFileName: embeddedMokuroName ?? (legacyOcr.size > 0 ? "_ocr/*.json" : null),
      totalChars: cumulative,
      pages,
    },
    pageUrls,
    objectUrlsToRevoke,
    coverDataUrl: pageUrls.get(0) ?? null,
  };
}

export function applyMokuroJsonToMockManga(
  existing: MockParsedManga,
  fileName: string,
  mokuroText: string,
): MockParsedManga {
  const parsed = JSON.parse(mokuroText) as RawMokuroJson;
  const byStem = new Map<string, NonNullable<RawMokuroJson["pages"]>[number]>();
  for (const p of parsed.pages ?? []) {
    if (p.img_path) {
      byStem.set(stemLower(p.img_path), p);
    }
  }
  let cumulative = 0;
  const pages: MangaPageInfo[] = existing.manifest.pages.map((page, idx) => {
    const ocr =
      byStem.get(stemLower(page.fileName)) ??
      (parsed.pages && parsed.pages.length === existing.manifest.pages.length && byStem.size === 0
        ? parsed.pages[idx]
        : undefined);
    const { blocks, chars } = parseMokuroBlocks(ocr?.blocks);
    const start = cumulative;
    cumulative += chars;
    return {
      ...page,
      width: ocr?.img_width || page.width,
      height: ocr?.img_height || page.height,
      charCount: chars,
      cumulativeCharStart: start,
      cumulativeCharEnd: cumulative,
      blocks,
    };
  });
  return {
    ...existing,
    manifest: {
      ...existing.manifest,
      hasMokuro: true,
      mokuroSource: "attached",
      mokuroFileName: fileName,
      totalChars: cumulative,
      pages,
    },
  };
}

export function clearMokuroFromMockManga(existing: MockParsedManga): MockParsedManga {
  const pages = existing.manifest.pages.map((page) => ({
    ...page,
    charCount: 0,
    cumulativeCharStart: 0,
    cumulativeCharEnd: 0,
    blocks: [],
  }));
  return {
    ...existing,
    manifest: {
      ...existing.manifest,
      hasMokuro: false,
      mokuroSource: "none",
      mokuroFileName: null,
      totalChars: 0,
      pages,
    },
  };
}

export function searchMockManga(
  parsed: MockParsedManga,
  query: string,
  limit = 60,
): MangaSearchMatch[] {
  const needle = query.trim().toLowerCase();
  if (!needle) return [];
  const cap = Math.max(1, Math.min(200, limit));
  const out: MangaSearchMatch[] = [];

  for (const page of parsed.manifest.pages) {
    for (const block of page.blocks) {
      if (!block.text) continue;
      const hay = block.text.toLowerCase();
      let from = 0;
      while (from < hay.length) {
        const idx = hay.indexOf(needle, from);
        if (idx < 0) break;
        const start = Math.max(0, idx - 24);
        const end = Math.min(block.text.length, idx + needle.length + 24);
        const snippet = `${start > 0 ? "…" : ""}${block.text.slice(start, end)}${end < block.text.length ? "…" : ""}`;
        out.push({
          pageIndex: page.index,
          pageNumber: page.pageNumber,
          blockIndex: block.blockIndex,
          snippet,
          matchText: block.text.slice(idx, idx + needle.length),
          charOffset: idx,
        });
        if (out.length >= cap) return out;
        from = idx + Math.max(1, needle.length);
      }
    }
  }
  return out;
}
